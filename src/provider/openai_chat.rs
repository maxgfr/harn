use super::{Event, ModelRef, Provider, ProviderError, Request, finish, http_post, sse::Sse};
use crate::message::{Block, Message, Role, StopReason, Usage, for_model};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::BufReader,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct OpenAiChat {
    model: ModelRef,
    base_url: String,
    api_key: Option<String>,
}

impl OpenAiChat {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            api_key,
        }
    }

    fn payload(&self, req: &Request) -> Value {
        let mut messages = Vec::new();
        if !req.system.is_empty() {
            messages.push(json!({"role":"system","content":req.system}));
        }
        for m in for_model(&req.messages, &self.model) {
            let mut text = String::new();
            let mut thinking = String::new();
            let mut calls = Vec::new();
            let mut results = Vec::new();
            for block in m.content {
                match block {
                    Block::Text { text: t } => text.push_str(&t),
                    Block::Thinking { text, .. } => thinking.push_str(&text),
                    Block::ToolCall { id, name, arguments } => calls.push(json!({"id":id,"type":"function","function":{"name":name,"arguments":match arguments { Value::String(raw) => raw, other => other.to_string() }}})),
                    Block::ToolResult { call_id, content, .. } => results.push(json!({"role":"tool","tool_call_id":call_id,"content":content})),
                }
            }
            if m.role == Role::Assistant || !text.is_empty() {
                let mut msg = json!({"role":if m.role == Role::Assistant {"assistant"} else {"user"},"content":text});
                if !calls.is_empty() {
                    msg["tool_calls"] = json!(calls);
                }
                if !thinking.is_empty() {
                    msg["reasoning_content"] = json!(thinking);
                }
                messages.push(msg);
            }
            messages.extend(results);
        }
        let mut body = json!({"model":self.model.model,"messages":messages,"max_tokens":req.max_tokens,"stream":true,"stream_options":{"include_usage":true}});
        if self.model.provider == "openai" {
            body.as_object_mut()
                .expect("request is an object")
                .remove("max_tokens");
            body["max_completion_tokens"] = json!(req.max_tokens);
        }
        if !req.tools.is_empty() {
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

impl Provider for OpenAiChat {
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
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let auth = self.api_key.as_ref().map(|k| format!("Bearer {k}"));
        let headers: Vec<_> = auth
            .as_deref()
            .map(|a| ("authorization", a))
            .into_iter()
            .collect();
        let body = http_post(&url, &headers, &self.payload(req))?;
        let mut sse = Sse::new(BufReader::new(body.into_reader()));
        let mut calls = BTreeMap::<u64, Call>::new();
        let mut text = String::new();
        let mut thinking = String::new();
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
                message.usage = Some(Usage {
                    input: u
                        .get("prompt_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .saturating_sub(read),
                    output: u
                        .get("completion_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    cache_read: read,
                    cache_write: 0,
                });
            }
            let choice = &v["choices"][0];
            let d = &choice["delta"];
            if let Some(delta) = d["content"].as_str() {
                text.push_str(delta);
                on(&Event::TextDelta(delta.into()));
            }
            if let Some(delta) = d["reasoning_content"].as_str().or(d["reasoning"].as_str()) {
                thinking.push_str(delta);
                on(&Event::ThinkingDelta(delta.into()));
            }
            if let Some(deltas) = d["tool_calls"].as_array() {
                for delta in deltas {
                    let c = calls
                        .entry(delta["index"].as_u64().unwrap_or(0))
                        .or_default();
                    if let Some(id) = delta["id"].as_str() {
                        c.id.push_str(id);
                    }
                    if let Some(name) = delta["function"]["name"].as_str() {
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
                    "content_filter" => StopReason::Error,
                    _ => StopReason::Stop,
                });
            }
        }
        if !completed && message.stop_reason.is_none() && !cancel.load(Ordering::Relaxed) {
            return Err(ProviderError::io(std::io::Error::from(
                std::io::ErrorKind::UnexpectedEof,
            )));
        }
        if !thinking.is_empty() {
            message.content.push(Block::Thinking {
                text: thinking,
                signature: None,
                opaque: None,
            });
        }
        if !text.is_empty() {
            message.content.push(Block::Text { text });
        }
        for c in calls.into_values() {
            message.content.push(Block::ToolCall {
                id: c.id,
                name: c.name,
                arguments: serde_json::from_str(&c.args).unwrap_or(Value::String(c.args)),
            });
        }
        message.stop_reason.get_or_insert(StopReason::Stop);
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
