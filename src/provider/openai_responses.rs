use super::{
    Event, ModelRef, Provider, ProviderError, Request, StreamingClient, finish, http_post, sse::Sse,
};
use crate::{
    auth::{ChatGptSession, USAGE_URL},
    message::{Block, Message, Replay, Role, StopReason, Usage, keep_thinking},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::BufReader,
    sync::atomic::{AtomicBool, Ordering},
};

const NAMESPACE: &str = "harn";

enum Auth {
    ApiKey(Option<String>),
    ChatGpt(ChatGptSession),
}

pub struct OpenAiResponses {
    model: ModelRef,
    base_url: String,
    http: StreamingClient,
    fallback_key: std::sync::OnceLock<String>,
    auth: Auth,
}

impl OpenAiResponses {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            fallback_key: Default::default(),
            http: StreamingClient::new(false),
            auth: Auth::ApiKey(api_key),
        }
    }

    pub fn chatgpt(model: ModelRef, session: ChatGptSession) -> Self {
        let base_url = crate::auth::resource_base();
        Self {
            model,
            fallback_key: Default::default(),
            http: StreamingClient::new(base_url.starts_with("http://127.0.0.1:")),
            base_url,
            auth: Auth::ChatGpt(session),
        }
    }

    fn plan(&self) -> bool {
        matches!(self.auth, Auth::ChatGpt(_))
    }

    fn payload(&self, req: &Request) -> Value {
        let mut input = Vec::new();
        // GPT-6.2 renders top-level instructions after input, outside cache breakpoints.
        if !req.system.is_empty() {
            input.push(json!({"type":"message","role":"developer","content":req.system}));
        }
        let mut names = BTreeMap::new();
        let mut foreign = std::collections::HashSet::new();
        for m in &req.messages {
            let compatible = m
                .replay
                .as_ref()
                .is_none_or(|r| r.api == "openai-responses")
                && m.model
                    .as_ref()
                    .is_some_and(|model| model.provider == self.model.provider);
            for (index, block) in m.content.iter().enumerate() {
                match block {
                    Block::Text { text } => {
                        let mut item = json!({"type":"message","role":if m.role==Role::Assistant {"assistant"} else {"user"},"content":text});
                        if compatible
                            && let Some(phase) =
                                m.replay.as_ref().and_then(|r| r.phases.get(&index))
                        {
                            item["phase"] = json!(phase);
                        }
                        input.push(item);
                    }
                    Block::Thinking {
                        opaque: Some(item), ..
                    } if keep_thinking(m, &self.model, "openai-responses")
                        && item["type"] == "reasoning"
                        && item["encrypted_content"].is_string() =>
                    {
                        let mut item = item.clone();
                        if let Some(o) = item.as_object_mut() {
                            o.remove("id");
                            o.remove("status");
                        }
                        input.push(item);
                    }
                    Block::Thinking { .. } => {}
                    Block::Image { media_type, data } => input.push(json!({"type":"message","role":"user","content":[{"type":"input_image","image_url":crate::message::data_url(media_type, data)}]})),
                    Block::ToolCall {
                        id,
                        name,
                        arguments,
                    } => {
                        if !compatible && m.model.is_some() {
                            foreign.insert(id);
                            input.push(json!({"role":"assistant","content":format!("Previous tool call {name} ({id}): {arguments}")}));
                            continue;
                        }
                        let mut item = json!({"type":"function_call","call_id":id,"name":name});
                        item["arguments"] =
                            Value::String(crate::message::wire_arguments(m, id, arguments));
                        if let Some(ns) = m
                            .replay
                            .as_ref()
                            .and_then(|r| r.namespaces.get(id))
                            .map(String::as_str)
                            .or_else(|| self.plan().then_some(NAMESPACE))
                        {
                            item["namespace"] = json!(ns);
                            names.insert(id, (name, ns));
                        }
                        input.push(item);
                    }
                    Block::ToolResult {
                        call_id, content, ..
                    } => {
                        if foreign.remove(call_id) {
                            input.push(json!({"role":"user","content":format!("Previous tool result ({call_id}): {content}")}));
                            continue;
                        }
                        let mut item = json!({"type":"function_call_output","call_id":call_id,"output":content});
                        if let Some((name, ns)) = names.get(call_id) {
                            item["namespace"] = json!(ns);
                            item["name"] = json!(name);
                        }
                        input.push(item);
                    }
                }
            }
        }
        let mut body = json!({"model":self.model.model,"store":false,"stream":true,"include":["reasoning.encrypted_content"]});
        body["input"] = Value::Array(input);
        body["prompt_cache_key"] = json!(req.cache_key(&self.fallback_key));
        if !self.plan() {
            body["max_output_tokens"] = json!(req.max_tokens);
        }
        if let Some(effort) = &req.reasoning {
            body["reasoning"] = json!({"effort":effort,"summary":"auto"});
        }
        if !req.tools.is_empty() {
            body["parallel_tool_calls"] = json!(true);
            let functions: Vec<_> = req.tools.iter().map(|t| json!({"type":"function","name":t.name,"description":t.description,"parameters":t.parameters,"strict":false})).collect();
            let mut tools = Value::Array(functions);
            if self.plan() {
                let mut namespace =
                    json!({"type":"namespace","name":NAMESPACE,"description":"Local harn tools"});
                namespace["tools"] = tools;
                tools = Value::Array(vec![namespace]);
            }
            body["tools"] = tools;
        }
        body
    }

    fn open(
        &self,
        agent: &ureq::Agent,
        cancel: &AtomicBool,
        req: &Request,
    ) -> Result<ureq::Body, ProviderError> {
        let url = format!("{}/responses", self.base_url.trim_end_matches('/'));
        let payload = self.payload(req).to_string();
        let send = |token: Option<&str>| {
            let auth = token.map(|t| format!("Bearer {t}"));
            let mut headers: Vec<_> = auth
                .as_deref()
                .map(|s| ("authorization", s))
                .into_iter()
                .collect();
            if self.plan() {
                let id = req.cache_key(&self.fallback_key);
                headers.push(("session-id", id));
                headers.push(("thread-id", id));
                headers.push(("x-client-request-id", id));
            }
            http_post(agent, &url, &headers, &payload)
        };
        let body = match &self.auth {
            Auth::ApiKey(key) => send(key.as_deref()),
            Auth::ChatGpt(session) => {
                let token = session.access_token_cancellable(None, cancel)?;
                match send(Some(&token)) {
                    Err(e) if e.status == Some(401) => send(Some(
                        &session.access_token_cancellable(Some(&token), cancel)?,
                    )),
                    other => other,
                }
            }
        };
        body.map_err(|mut e| {
            if self.plan()
                && let Some(value) = e
                    .body
                    .as_deref()
                    .and_then(|b| serde_json::from_str::<Value>(b).ok())
            {
                apply_plan_error(&mut e, &value["error"]);
            }
            e
        })
    }
}

fn apply_plan_error(error: &mut ProviderError, value: &Value) {
    // Use known machine codes, not arbitrary server messages that may echo secrets.
    let message = match value["code"].as_str().unwrap_or_default() {
        "subscription_sharing_usage_limit_exceeded" => {
            format!("ChatGPT plan usage limit reached; see {USAGE_URL}")
        }
        "subscription_sharing_user_not_eligible" => {
            "ChatGPT plan usage is unavailable for this account or workspace".into()
        }
        "subscription_sharing_unsupported_capability" => {
            "ChatGPT plan usage does not support this request capability".into()
        }
        "subscription_sharing_route_not_supported" => {
            "ChatGPT plan usage does not support this endpoint".into()
        }
        "subscription_sharing_invalid_user" => {
            "ChatGPT subscriber identity was not accepted; check the selected account".into()
        }
        "chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context" => {
            "ChatGPT plan permission was not accepted; check the selected account and grant".into()
        }
        "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable" => {
            error.transient = true;
            error.message = "ChatGPT plan usage is temporarily unavailable".into();
            return;
        }
        _ => return,
    };
    error.message = message;
    error.no_retry = true;
}

#[derive(Default)]
struct Item {
    text: String,
    thinking: String,
    id: String,
    name: String,
    args: String,
    opaque: Option<Value>,
    phase: Option<String>,
    namespace: Option<String>,
    status: Option<String>,
}

impl Item {
    fn update(&mut self, item: &Value, on: &mut dyn FnMut(&Event)) {
        match item["type"].as_str() {
            Some("function_call") => {
                if let Some(ns) = item["namespace"].as_str() {
                    self.namespace = Some(ns.into());
                }
                if let Some(status) = item["status"].as_str() {
                    self.status = Some(status.into());
                }
                let first = self.id.is_empty();
                if let Some(id) = item["call_id"].as_str() {
                    self.id = id.into();
                }
                if let Some(name) = item["name"].as_str() {
                    self.name = name.into();
                }
                if first && !self.id.is_empty() {
                    on(&Event::ToolCallStart {
                        id: self.id.clone(),
                        name: self.name.clone(),
                    });
                }
                if let Some(args) = item["arguments"].as_str().filter(|s| !s.is_empty()) {
                    self.args = args.into();
                }
            }
            Some("reasoning") => {
                if let Some(summary) = item["summary"].as_array() {
                    let text = summary
                        .iter()
                        .filter_map(|s| s["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        self.thinking = text;
                    }
                }
                if item["encrypted_content"].is_string() {
                    self.opaque = Some(item.clone());
                }
            }
            Some("message") => {
                if let Some(phase) = item["phase"].as_str() {
                    self.phase = Some(phase.into());
                }
                if let Some(content) = item["content"].as_array() {
                    let text = content
                        .iter()
                        .filter_map(|s| s["text"].as_str().or(s["refusal"].as_str()))
                        .collect::<String>();
                    if !text.is_empty() {
                        if let Some(extra) = text.strip_prefix(&self.text)
                            && !extra.is_empty()
                        {
                            on(&Event::TextDelta(extra.into()));
                        }
                        self.text = text;
                    }
                }
            }
            _ => {}
        }
    }

    fn blocks(self, replay: &mut Replay) -> Vec<Block> {
        let mut blocks = Vec::new();
        if !self.thinking.is_empty() || self.opaque.is_some() {
            blocks.push(Block::Thinking {
                text: self.thinking,
                signature: None,
                opaque: self.opaque,
            });
        }
        if !self.text.is_empty() {
            blocks.push(Block::Text { text: self.text });
        }
        if !self.id.is_empty() {
            blocks.push(Block::ToolCall {
                arguments: replay.parse_arguments(&self.id, self.args),
                id: self.id,
                name: self.name,
            });
        }
        blocks
    }
}

impl Provider for OpenAiResponses {
    fn default_max_tokens(&self) -> u32 {
        super::openai_max_tokens(&self.model.model)
    }
    fn filters_history(&self) -> bool {
        true
    }
    fn stream(
        &self,
        req: &Request,
        on: &mut dyn FnMut(&Event),
        cancel: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        self.http.run(cancel, |agent| {
            let mut message = Message::assistant(&self.model);
            if cancel.load(Ordering::Relaxed) {
                return Ok(finish(message, cancel, on));
            }
            let body = self.open(agent, cancel, req)?;
            let mut sse = Sse::new(BufReader::new(body.into_reader()));
            let mut items = BTreeMap::<u64, Item>::new();
            while let Some(frame) = sse.next_frame(cancel).map_err(ProviderError::io)? {
                if frame.data == "[DONE]" {
                    break;
                }
                let v: Value = serde_json::from_str(&frame.data)
                    .map_err(|_| ProviderError::new("invalid Responses stream JSON"))?;
                let kind = v["type"].as_str().or(frame.event.as_deref()).unwrap_or("");
                let index = super::item_index(v["output_index"].as_u64().unwrap_or(0))?;
                match kind {
                    "response.output_item.added" | "response.output_item.done" => {
                        let item = items.entry(index).or_default();
                        item.update(&v["item"], on);
                        if kind == "response.output_item.done"
                            && v["item"].get("status").is_none()
                            && item.status.as_deref() == Some("in_progress")
                        {
                            item.status = Some("completed".into());
                        }
                    }
                    "response.output_text.delta"
                    | "response.refusal.delta"
                    | "response.reasoning_summary_text.delta"
                    | "response.function_call_arguments.delta" => {
                        if let Some(delta) = v["delta"].as_str() {
                            let item = items.entry(index).or_default();
                            match kind {
                                "response.output_text.delta" | "response.refusal.delta" => {
                                    item.text.push_str(delta);
                                    on(&Event::TextDelta(delta.into()));
                                }
                                "response.reasoning_summary_text.delta" => {
                                    item.thinking.push_str(delta);
                                    on(&Event::ThinkingDelta(delta.into()));
                                }
                                _ => {
                                    item.args.push_str(delta);
                                    on(&Event::ToolCallDelta {
                                        id: item.id.clone(),
                                        partial_json: delta.into(),
                                    });
                                }
                            }
                        }
                    }
                    "response.completed" | "response.incomplete" => {
                        let response = &v["response"];
                        if let Some(output) = response["output"].as_array() {
                            for (i, item) in output.iter().enumerate() {
                                items
                                    .entry(super::item_index(i as u64)?)
                                    .or_default()
                                    .update(item, on);
                            }
                        }
                        if kind == "response.completed"
                            && items.values().any(|i| {
                                !i.id.is_empty()
                                    && i.status.as_deref().is_some_and(|s| s != "completed")
                            })
                        {
                            return Err(ProviderError::new("incomplete Responses tool call"));
                        }
                        let u = &response["usage"];
                        if u.is_object() {
                            let cache = u["input_tokens_details"]["cached_tokens"]
                                .as_u64()
                                .unwrap_or(0);
                            let write = u["input_tokens_details"]["cache_write_tokens"]
                                .as_u64()
                                .unwrap_or(0);
                            message.usage = Some(Usage {
                                input: u["input_tokens"]
                                    .as_u64()
                                    .unwrap_or(0)
                                    .saturating_sub(cache)
                                    .saturating_sub(write),
                                output: u["output_tokens"].as_u64().unwrap_or(0),
                                cache_read: cache,
                                cache_write: write,
                            });
                        }
                        message.stop_reason = Some(if kind == "response.incomplete" {
                            match response["incomplete_details"]["reason"].as_str() {
                                Some("max_output_tokens") => StopReason::Length,
                                other => {
                                    return Err(ProviderError::new(format!(
                                        "Responses incomplete: {}",
                                        other.unwrap_or("unspecified reason")
                                    )));
                                }
                            }
                        } else if items.values().any(|i| !i.id.is_empty()) {
                            StopReason::ToolUse
                        } else {
                            StopReason::Stop
                        });
                        break;
                    }
                    "response.failed" | "error" => {
                        let err = if kind == "response.failed" {
                            &v["response"]["error"]
                        } else if v["error"].is_object() {
                            &v["error"]
                        } else {
                            &v
                        };
                        let mut error = ProviderError::stream_error(err);
                        if self.plan() {
                            apply_plan_error(&mut error, err);
                        }
                        return Err(error);
                    }
                    _ => {}
                }
            }
            if message.stop_reason.is_none() && !cancel.load(Ordering::Relaxed) {
                return Err(ProviderError::io(std::io::Error::from(
                    std::io::ErrorKind::UnexpectedEof,
                )));
            }
            let mut replay = Replay {
                api: "openai-responses".into(),
                ..Default::default()
            };
            for mut item in items.into_values() {
                if let Some(ns) = item.namespace.take() {
                    replay.namespaces.insert(item.id.clone(), ns);
                }
                let phase = item.phase.take();
                for block in item.blocks(&mut replay) {
                    if matches!(block, Block::Text { .. })
                        && let Some(phase) = &phase
                    {
                        replay.phases.insert(message.content.len(), phase.clone());
                    }
                    message.content.push(block);
                }
            }
            message.replay = Some(replay);
            Ok(finish(message, cancel, on))
        })
    }
}

#[cfg(test)]
mod tests;
