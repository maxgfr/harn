use super::{
    Event, ModelRef, Provider, ProviderError, Request, StreamingClient, finish, http_post, sse::Sse,
};
use crate::message::{Block, Message, Role, StopReason, Usage, keep_thinking};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::BufReader,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct OpenAiChat {
    model: ModelRef,
    base_url: String,
    http: StreamingClient,
    fallback_key: std::sync::OnceLock<String>,
    api_key: Option<String>,
    automatic_cache: bool,
    monitor: std::cell::RefCell<super::ollama::Monitor>,
}

impl OpenAiChat {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            fallback_key: Default::default(),
            http: StreamingClient::new(false),
            api_key,
            automatic_cache: false,
            monitor: Default::default(),
        }
    }

    fn payload(&self, req: &Request) -> Value {
        let mut messages = Vec::new();
        if !req.system.is_empty() {
            messages.push(json!({"role":"system","content":req.system}));
        }
        for m in &req.messages {
            let mut text = String::new();
            let mut thinking = String::new();
            let mut calls = Vec::new();
            let mut results = Vec::new();
            let mut images = Vec::new();
            let mut details = None;
            for block in &m.content {
                match block {
                    Block::Text { text: t } => text.push_str(t),
                    Block::Thinking {text,opaque,..} if keep_thinking(m,&self.model,"openai-chat") => {
                        thinking.push_str(text);
                        if let Some(value) = opaque.as_ref().filter(|v|v.is_array()) {details=Some(value);}
                    }
                    Block::Thinking {..} => {}
                    Block::ToolCall { id, name, arguments } => calls.push(json!({"id":id,"type":"function","function":{"name":name,"arguments":crate::message::wire_arguments(m,id,arguments)}})),
                    Block::ToolResult { call_id, content, .. } => results.push(json!({"role":"tool","tool_call_id":call_id,"content":content})),
                    Block::Image { media_type, data } => images.push(json!({"type":"image_url","image_url":{"url":crate::message::data_url(media_type,data)}})),
                }
            }
            if !text.is_empty()
                || !thinking.is_empty()
                || details.is_some()
                || !calls.is_empty()
                || !images.is_empty()
            {
                let content = if images.is_empty() {
                    json!(text)
                } else {
                    images.insert(0, json!({"type":"text","text":text}));
                    Value::Array(images)
                };
                let mut msg = json!({"role":if m.role == Role::Assistant {"assistant"} else {"user"},"content":content});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                if let Some(details) = details {
                    msg["reasoning_details"] = details.clone();
                } else if !thinking.is_empty() {
                    msg["reasoning_content"] = Value::String(thinking);
                }
                messages.push(msg);
            }
            messages.extend(results);
        }
        let mut body = json!({"model":self.model.model,"max_tokens":req.max_tokens,"stream":true,"stream_options":{"include_usage":true}});
        if self.model.provider == "openrouter" && self.model.model.starts_with("anthropic/") {
            if self.automatic_cache {
                body["cache_control"] = json!({"type":"ephemeral"});
            }
            let last = (!self.automatic_cache).then(|| messages.len().saturating_sub(1));
            for (i, message) in messages.iter_mut().enumerate() {
                if (message["role"] == "system" || Some(i) == last)
                    && let Some(text) = message["content"].as_str().filter(|s| !s.is_empty())
                {
                    message["content"] =
                        json!([{"type":"text","text":text,"cache_control":{"type":"ephemeral"}}]);
                }
            }
        }

        body["messages"] = Value::Array(messages);
        if matches!(self.model.provider.as_str(), "openai" | "openrouter") {
            body["prompt_cache_key"] = json!(req.cache_key(&self.fallback_key));
        }
        if self.model.provider == "openai" {
            body.as_object_mut()
                .expect("request is an object")
                .remove("max_tokens");
            body["max_completion_tokens"] = json!(req.max_tokens);
        }
        if !req.tools.is_empty() {
            if matches!(self.model.provider.as_str(), "openai" | "openrouter") {
                body["parallel_tool_calls"] = json!(true);
            }
            body["tools"] = json!(req.tools.iter().map(|t| json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.parameters}})).collect::<Vec<_>>());
        }
        if let Some(reasoning) = &req.reasoning {
            if self.model.provider == "openrouter" {
                body["reasoning"] = json!({"effort":reasoning});
            } else {
                body["reasoning_effort"] = json!(reasoning);
            }
        }
        body
    }
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    args: String,
    started: bool,
}

/// Tool calls being streamed, by index and order of appearance under that index.
#[derive(Default)]
struct Calls {
    all: BTreeMap<(u64, usize), Call>,
    /// The call each index spoke of last: fragments without an id continue it.
    current: BTreeMap<u64, usize>,
}

impl Calls {
    /// The call a delta belongs to. Some compatible servers send every parallel call under
    /// one index (or none): a known id then returns to its call, and another complete id
    /// and name start a new one.
    fn slot(&mut self, index: u64, delta: &Value) -> Result<&mut Call, ProviderError> {
        let id = delta["id"].as_str().unwrap_or("");
        let name = delta["function"]["name"].as_str().unwrap_or("");
        let same_index = || self.all.range((index, 0)..=(index, usize::MAX));
        let known = same_index().find(|(_, c)| !id.is_empty() && c.id == id);
        let slot = match (known, self.current.get(&index)) {
            (Some(((_, n), _)), _) => *n,
            (None, None) => 0,
            (None, Some(&n)) => {
                let c = &self.all[&(index, n)];
                let another =
                    !id.is_empty() && !name.is_empty() && !c.id.is_empty() && !c.name.is_empty();
                if another { same_index().count() } else { n }
            }
        };
        if self.all.len() > super::MAX_ITEMS {
            return Err(ProviderError::new("too many tool calls"));
        }
        self.current.insert(index, slot);
        Ok(self.all.entry((index, slot)).or_default())
    }
}

fn merge_details(
    details: &mut BTreeMap<u64, Value>,
    deltas: &[Value],
) -> Result<(), ProviderError> {
    for (pos, delta) in deltas.iter().enumerate() {
        let index = super::item_index(delta["index"].as_u64().unwrap_or(pos as u64))?;
        let item = details.entry(index).or_insert_with(|| json!({}));
        for (key, value) in delta
            .as_object()
            .ok_or_else(|| ProviderError::new("invalid reasoning detail"))?
        {
            if matches!(key.as_str(), "text" | "summary" | "data" | "signature")
                && let (Some(old), Some(fragment)) = (item.get_mut(key), value.as_str())
                && let Value::String(old) = old
            {
                old.push_str(fragment);
                continue;
            }
            item[key] = value.clone();
        }
    }
    Ok(())
}

impl Provider for OpenAiChat {
    fn automatic_cache(&mut self, enabled: bool) {
        self.automatic_cache = enabled;
    }
    fn default_max_tokens(&self) -> u32 {
        if self.model.provider == "openai" {
            super::openai_max_tokens(&self.model.model)
        } else {
            8192
        }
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
            let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
            let auth = self.api_key.as_ref().map(|k| format!("Bearer {k}"));
            let headers: Vec<_> = auth
                .as_deref()
                .map(|a| ("authorization", a))
                .into_iter()
                .collect();
            let payload = self.payload(req).to_string();
            let body = http_post(agent, &url, &headers, &payload)?;
            let mut sse = Sse::new(BufReader::new(body.into_reader()));
            message.replay = Some(crate::message::Replay {
                api: "openai-chat".into(),
                ..Default::default()
            });
            let mut calls = Calls::default();
            let mut text = String::new();
            let mut thinking = String::new();
            let mut details = BTreeMap::new();
            let mut completed = false;
            while let Some(frame) = sse.next_frame(cancel).map_err(ProviderError::io)? {
                if frame.data == "[DONE]" {
                    completed = true;
                    break;
                }
                let v: Value = serde_json::from_str(&frame.data)
                    .map_err(|_| ProviderError::new("invalid Chat Completions stream JSON"))?;
                if !v["error"].is_null() {
                    return Err(ProviderError::stream_error(&v["error"]));
                }
                if let Some(u) = v["usage"].as_object() {
                    let read = u
                        .get("prompt_tokens_details")
                        .and_then(|d| d["cached_tokens"].as_u64())
                        .unwrap_or(0);
                    let write = u
                        .get("prompt_tokens_details")
                        .and_then(|d| d["cache_write_tokens"].as_u64())
                        .unwrap_or(0);
                    message.usage = Some(Usage {
                        input: u
                            .get("prompt_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                            .saturating_sub(read)
                            .saturating_sub(write),
                        output: u
                            .get("completion_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        cache_read: read,
                        cache_write: write,
                    });
                }
                let choice = &v["choices"][0];
                let d = &choice["delta"];
                if let Some(deltas) = d["reasoning_details"].as_array() {
                    merge_details(&mut details, deltas)?;
                }
                for delta in [d["content"].as_str(), d["refusal"].as_str()]
                    .into_iter()
                    .flatten()
                {
                    text.push_str(delta);
                    on(&Event::TextDelta(delta.into()));
                }
                if let Some(delta) = d["reasoning_content"].as_str().or(d["reasoning"].as_str()) {
                    thinking.push_str(delta);
                    on(&Event::ThinkingDelta(delta.into()));
                }
                if let Some(deltas) = d["tool_calls"].as_array() {
                    if deltas.len() > super::MAX_ITEMS {
                        return Err(ProviderError::new("too many tool deltas"));
                    }
                    for delta in deltas {
                        let index = super::item_index(delta["index"].as_u64().unwrap_or(0))?;
                        let c = calls.slot(index, delta)?;
                        let repeated = !c.id.is_empty() && delta["id"] == c.id.as_str();
                        if let Some(id) = delta["id"].as_str().filter(|_| !repeated) {
                            c.id.push_str(id);
                        }
                        if let Some(name) = delta["function"]["name"]
                            .as_str()
                            .filter(|name| !repeated || c.name != *name)
                        {
                            c.name.push_str(name);
                        }
                        if !c.started && !c.id.is_empty() && !c.name.is_empty() {
                            c.started = true;
                            on(&Event::ToolCallStart {
                                id: c.id.clone(),
                                name: c.name.clone(),
                            });
                        }
                        if let Some(args) = delta["function"]["arguments"].as_str() {
                            c.args.push_str(args);
                            on(&Event::ToolCallDelta {
                                id: c.id.clone(),
                                partial_json: args.into(),
                            });
                        }
                    }
                }
                if let Some(reason) = choice["finish_reason"].as_str() {
                    message.stop_reason = Some(match reason {
                        "tool_calls" | "function_call" => StopReason::ToolUse,
                        "length" => StopReason::Length,
                        "stop" => StopReason::Stop,
                        other => {
                            return Err(ProviderError::new(format!(
                                "Chat Completions stopped: {other}"
                            )));
                        }
                    });
                }
            }
            if message.stop_reason.is_none() && completed && !cancel.load(Ordering::Relaxed) {
                return Err(ProviderError::new("missing Chat Completions finish reason"));
            }
            if !completed && message.stop_reason.is_none() && !cancel.load(Ordering::Relaxed) {
                return Err(ProviderError::io(std::io::Error::from(
                    std::io::ErrorKind::UnexpectedEof,
                )));
            }
            if completed {
                sse.finish();
            }
            if !thinking.is_empty() || !details.is_empty() {
                message.content.push(Block::Thinking {
                    text: thinking,
                    signature: None,
                    opaque: (!details.is_empty())
                        .then(|| Value::Array(details.into_values().collect())),
                });
            }
            if !text.is_empty() {
                message.content.push(Block::Text { text });
            }
            // Some compatible servers report "stop" alongside complete tool calls.
            if !calls.all.is_empty() && message.stop_reason == Some(StopReason::Stop) {
                message.stop_reason = Some(StopReason::ToolUse);
            }
            for c in calls.all.into_values() {
                message.content.push(Block::ToolCall {
                    arguments: message
                        .replay
                        .as_mut()
                        .expect("chat replay")
                        .parse_arguments(&c.id, c.args),
                    id: c.id,
                    name: c.name,
                });
            }
            if self.model.provider == "ollama"
                && !cancel.load(Ordering::Relaxed)
                && let Some(warning) = self.monitor.borrow_mut().check(
                    &req.session_id,
                    &self.base_url,
                    &self.model.model,
                    self.api_key.as_deref(),
                    payload.len(),
                )
            {
                eprintln!("{}", crate::terminal::stderr(&warning));
            }
            message.stop_reason.get_or_insert(StopReason::Stop);
            Ok(finish(message, cancel, on))
        })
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
    fn chat_cache_routing_and_parallel_parameters() {
        for name in ["openai", "openrouter", "ollama", "custom"] {
            let provider = OpenAiChat::new(format!("{name}/test").parse().unwrap(), "", None);
            let mut req = request();
            req.tools = crate::tools::default_tools()
                .iter()
                .map(|t| t.spec())
                .collect();
            let first = provider.payload(&req);
            req.messages.push(Message::text(Role::User, "next"));
            let second = provider.payload(&req);
            if matches!(name, "openai" | "openrouter") {
                assert_eq!(first["parallel_tool_calls"], true);
                assert!(
                    first["prompt_cache_key"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                );
                assert_eq!(first["prompt_cache_key"], second["prompt_cache_key"]);
            } else {
                assert!(first.get("prompt_cache_key").is_none());
                assert!(first.get("parallel_tool_calls").is_none());
            }
        }
    }

    #[test]
    fn user_images_become_content_parts() {
        let adapter = OpenAiChat::new("openai/test".parse().unwrap(), "http://localhost", None);
        let body = adapter.payload(&Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![Message::new(
                Role::User,
                vec![
                    Block::Text {
                        text: "see @a.png".into(),
                    },
                    Block::Image {
                        media_type: "image/png".into(),
                        data: "AAAA".into(),
                    },
                ],
            )],
            tools: vec![],
            max_tokens: 100,
            reasoning: None,
        });
        let content = &body["messages"][0]["content"];
        assert_eq!(content[0], json!({"type":"text","text":"see @a.png"}));
        assert_eq!(content[1]["image_url"]["url"], "data:image/png;base64,AAAA");
    }

    #[test]
    fn reasoning_payload() {
        for provider in ["openai", "openrouter", "ollama", "custom"] {
            let adapter = OpenAiChat::new(
                format!("{provider}/test").parse().unwrap(),
                "http://localhost",
                None,
            );
            let mut request = request();
            let body = adapter.payload(&request);
            assert!(body.get("reasoning").is_none());
            assert!(body.get("reasoning_effort").is_none());
            for level in ["none", "minimal", "low", "medium", "high", "xhigh"] {
                request.reasoning = Some(level.into());
                let body = adapter.payload(&request);
                if provider == "openrouter" {
                    assert_eq!(body["reasoning"], json!({"effort":level}));
                    assert!(body.get("reasoning_effort").is_none());
                } else {
                    assert_eq!(body["reasoning_effort"], level);
                    assert!(body.get("reasoning").is_none());
                }
            }
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn router_claude_marks_system_and_only_latest_content_part() {
        let req = Request {
            system: "instructions".into(),
            session_id: "id".into(),
            messages: vec![
                Message::text(Role::User, "first"),
                Message::new(
                    Role::User,
                    vec![Block::ToolResult {
                        call_id: "x".into(),
                        content: "ok".into(),
                        is_error: false,
                    }],
                ),
            ],
            tools: vec![],
            max_tokens: 100,
            reasoning: None,
        };
        for id in [
            "openrouter/anthropic/test",
            "openrouter/openai/test",
            "custom/anthropic/test",
        ] {
            let body = OpenAiChat::new(id.parse().unwrap(), "", None).payload(&req);
            let m = &body["messages"];
            assert_eq!(m[1]["content"], "first");
            if id == "openrouter/anthropic/test" {
                assert_eq!(body.to_string().matches("cache_control").count(), 2);
                for (i, t) in [(0, "instructions"), (2, "ok")] {
                    assert_eq!(
                        m[i]["content"],
                        json!([{"type":"text","text":t,"cache_control":{"type":"ephemeral"}}])
                    );
                }
            } else {
                assert_eq!(m[0]["content"], "instructions");
                assert_eq!(m[2]["content"], "ok");
            }
        }
    }
}
