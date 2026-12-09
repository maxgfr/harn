use super::{Event, ModelRef, Provider, ProviderError, Request, finish, http_post, sse::Sse};
use crate::{
    auth::{ChatGptSession, USAGE_URL},
    message::{Block, Message, Role, StopReason, Usage, for_model},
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
    auth: Auth,
}

impl OpenAiResponses {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            auth: Auth::ApiKey(api_key),
        }
    }

    pub fn chatgpt(model: ModelRef, base_url: impl Into<String>, session: ChatGptSession) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            auth: Auth::ChatGpt(session),
        }
    }

    fn plan(&self) -> bool {
        matches!(self.auth, Auth::ChatGpt(_))
    }

    fn payload(&self, req: &Request) -> Value {
        let mut input = Vec::new();
        let mut names = BTreeMap::new();
        for m in for_model(&req.messages, &self.model) {
            let own_model = m.model.as_ref() == Some(&self.model);
            for block in m.content {
                match block {
                    Block::Text { text } => input.push(json!({"type":"message","role":if m.role == Role::Assistant {"assistant"} else {"user"},"content":text})),
                    Block::Thinking { opaque: Some(mut item), .. } if item["type"] == "reasoning" && item["encrypted_content"].is_string() => {
                        // Stateless requests cannot refer to server-side item IDs.
                        if let Some(o) = item.as_object_mut() { o.remove("id"); o.remove("status"); }
                        input.push(item);
                    }
                    Block::Thinking { .. } => {}
                    Block::ToolCall { id, name, arguments } => {
                        let mut item = json!({"type":"function_call","call_id":id,"name":name,"arguments":match arguments { Value::String(raw) => raw, other => other.to_string() }});
                        if self.plan() && own_model {
                            item["namespace"] = json!(NAMESPACE);
                            names.insert(id, name);
                        }
                        input.push(item);
                    }
                    Block::ToolResult { call_id, content, .. } => {
                        let mut item = json!({"type":"function_call_output","call_id":call_id,"output":content});
                        if let Some(name) = names.get(&call_id) {
                            item["namespace"] = json!(NAMESPACE);
                            item["name"] = json!(name);
                        }
                        input.push(item);
                    }
                }
            }
        }
        let mut body = json!({"model":self.model.model,"instructions":req.system,"input":input,"store":false,"stream":true,"include":["reasoning.encrypted_content"]});
        if !req.session_id.is_empty() {
            body["prompt_cache_key"] = json!(req.session_id);
        }
        if !self.plan() {
            body["max_output_tokens"] = json!(req.max_tokens);
        }
        if let Some(effort) = &req.reasoning {
            body["reasoning"] = json!({"effort":effort,"summary":"auto"});
        }
        if !req.tools.is_empty() {
            let functions: Vec<_> = req.tools.iter().map(|t| json!({"type":"function","name":t.name,"description":t.description,"parameters":t.parameters,"strict":false})).collect();
            body["tools"] = if self.plan() {
                json!([{"type":"namespace","name":NAMESPACE,"description":"Local harn tools","tools":functions}])
            } else {
                json!(functions)
            };
        }
        body
    }

    fn open(&self, req: &Request) -> Result<ureq::Body, ProviderError> {
        let url = format!("{}/responses", self.base_url.trim_end_matches('/'));
        let payload = self.payload(req);
        let send = |token: Option<&str>| {
            let auth = token.map(|t| format!("Bearer {t}"));
            let headers: Vec<_> = auth
                .as_deref()
                .map(|s| ("authorization", s))
                .into_iter()
                .collect();
            http_post(&url, &headers, &payload)
        };
        let body = match &self.auth {
            Auth::ApiKey(key) => send(key.as_deref()),
            Auth::ChatGpt(session) => {
                let token = session.access_token(None)?;
                match send(Some(&token)) {
                    Err(e) if e.status == Some(401) => {
                        send(Some(&session.access_token(Some(&token))?))
                    }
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
}

impl Item {
    fn update(&mut self, item: &Value, on: &mut dyn FnMut(&Event)) {
        match item["type"].as_str() {
            Some("function_call") => {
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
                if let Some(content) = item["content"].as_array() {
                    let text = content
                        .iter()
                        .filter_map(|s| s["text"].as_str().or(s["refusal"].as_str()))
                        .collect::<String>();
                    if !text.is_empty() {
                        self.text = text;
                    }
                }
            }
            _ => {}
        }
    }

    fn blocks(self) -> Vec<Block> {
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
                id: self.id,
                name: self.name,
                arguments: serde_json::from_str(&self.args).unwrap_or(Value::String(self.args)),
            });
        }
        blocks
    }
}

impl Provider for OpenAiResponses {
    fn stream(
        &self,
        req: &Request,
        on: &mut dyn FnMut(&Event),
        cancel: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        let mut message = Message::assistant(&self.model);
        if cancel.load(Ordering::Relaxed) {
            return Ok(finish(message, cancel, on));
        }
        let body = self.open(req)?;
        let mut sse = Sse::new(BufReader::new(body.into_reader()));
        let mut items = BTreeMap::<u64, Item>::new();
        while let Some(frame) = sse.next_frame(cancel).map_err(ProviderError::io)? {
            if frame.data == "[DONE]" {
                break;
            }
            let v: Value = serde_json::from_str(&frame.data)
                .map_err(|_| ProviderError::new("invalid Responses stream JSON"))?;
            let kind = v["type"].as_str().or(frame.event.as_deref()).unwrap_or("");
            let index = v["output_index"].as_u64().unwrap_or(0);
            match kind {
                "response.output_item.added" | "response.output_item.done" => {
                    items.entry(index).or_default().update(&v["item"], on)
                }
                "response.output_text.delta"
                | "response.reasoning_summary_text.delta"
                | "response.function_call_arguments.delta" => {
                    if let Some(delta) = v["delta"].as_str() {
                        let item = items.entry(index).or_default();
                        match kind {
                            "response.output_text.delta" => {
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
                            items.entry(i as u64).or_default().update(item, on);
                        }
                    }
                    let u = &response["usage"];
                    if u.is_object() {
                        let cache = u["input_tokens_details"]["cached_tokens"]
                            .as_u64()
                            .unwrap_or(0);
                        message.usage = Some(Usage {
                            input: u["input_tokens"]
                                .as_u64()
                                .unwrap_or(0)
                                .saturating_sub(cache),
                            output: u["output_tokens"].as_u64().unwrap_or(0),
                            cache_read: cache,
                            cache_write: 0,
                        });
                    }
                    message.stop_reason = Some(if kind == "response.incomplete" {
                        StopReason::Length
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
        message.content = items.into_values().flat_map(Item::blocks).collect();
        Ok(finish(message, cancel, on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 8192,
            reasoning: None,
        }
    }

    #[test]
    fn reasoning_payload() {
        let adapter =
            OpenAiResponses::new("openai/test".parse().unwrap(), "http://localhost", None);
        let mut request = request();
        assert!(adapter.payload(&request).get("reasoning").is_none());
        for level in ["none", "minimal", "low", "medium", "high", "xhigh"] {
            request.reasoning = Some(level.into());
            let body = adapter.payload(&request);
            assert_eq!(body["reasoning"], json!({"effort":level,"summary":"auto"}));
            assert!(body.get("reasoning_effort").is_none());
        }
    }
}
