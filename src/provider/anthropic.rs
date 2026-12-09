use super::{Event, ModelRef, Provider, ProviderError, Request, finish, http_post, sse::Sse};
use crate::message::{Block, Message, Role, StopReason, Usage, for_model};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::BufReader,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Anthropic {
    model: ModelRef,
    base_url: String,
    api_key: String,
}

impl Anthropic {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            api_key: api_key.into(),
        }
    }

    fn payload(&self, req: &Request) -> Value {
        let mut messages: Vec<Value> = for_model(&req.messages, &self.model).iter().map(|m| {
            let blocks: Vec<Value> = m.content.iter().filter_map(|b| Some(match b {
                Block::Text { text } => json!({"type":"text","text":text}),
                Block::Thinking { text, signature: Some(sig), .. } => json!({"type":"thinking","thinking":text,"signature":sig}),
                Block::Thinking { opaque: Some(item), .. } => item.clone(),
                Block::Thinking { .. } => return None,
                Block::ToolCall { id, name, arguments } => json!({"type":"tool_use","id":id,"name":name,"input":if arguments.is_object() { arguments.clone() } else { json!({}) }}),
                Block::ToolResult { call_id, content, is_error } => json!({"type":"tool_result","tool_use_id":call_id,"content":content,"is_error":is_error}),
            })).collect();
            json!({"role":if m.role == Role::Assistant {"assistant"} else {"user"}, "content":blocks})
        }).filter(|m| m["content"].as_array().is_some_and(|a| !a.is_empty())).collect();
        if let Some(last) = messages
            .iter_mut()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_array_mut())
            .and_then(|a| a.last_mut())
            .and_then(Value::as_object_mut)
        {
            last.insert("cache_control".into(), json!({"type":"ephemeral"}));
        }
        let mut body = json!({"model":self.model.model,"max_tokens":req.max_tokens,"stream":true,"messages":messages});
        if !req.system.is_empty() {
            body["system"] =
                json!([{"type":"text","text":req.system,"cache_control":{"type":"ephemeral"}}]);
        }
        if !req.tools.is_empty() {
            body["tools"] = json!(req.tools.iter().map(|t| json!({"name":t.name,"description":t.description,"input_schema":t.parameters})).collect::<Vec<_>>());
        }
        if let Some(reasoning) = req.reasoning.as_deref() {
            let budget = match reasoning {
                "minimal" => Some(1024),
                "low" => Some(2048),
                "medium" => Some(8192),
                "high" => Some(24576),
                "xhigh" => Some(48000),
                // Retain explicit token budgets for library callers.
                other => other.parse::<u32>().ok(),
            };
            if let Some(budget) = budget {
                body["thinking"] = json!({"type":"enabled","budget_tokens":budget});
                body["max_tokens"] = json!(req.max_tokens.max(budget.saturating_add(8192)));
            } else if reasoning == "adaptive" {
                body["thinking"] = json!({"type":"adaptive"});
            }
        }
        body
    }
}

struct Pending {
    block: Block,
    args: String,
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

fn update_usage(usage: &mut Usage, value: &Value) {
    for (target, name) in [
        (&mut usage.input, "input_tokens"),
        (&mut usage.output, "output_tokens"),
        (&mut usage.cache_read, "cache_read_input_tokens"),
        (&mut usage.cache_write, "cache_creation_input_tokens"),
    ] {
        if let Some(n) = value[name].as_u64() {
            *target = n;
        }
    }
}

impl Provider for Anthropic {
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
        let base = self.base_url.trim_end_matches('/');
        let url = if base.ends_with("/v1") {
            format!("{base}/messages")
        } else {
            format!("{base}/v1/messages")
        };
        let body = http_post(
            &url,
            &[
                ("x-api-key", &self.api_key),
                ("anthropic-version", "2023-06-01"),
            ],
            &self.payload(req),
        )?;
        let mut sse = Sse::new(BufReader::new(body.into_reader()));
        let mut blocks = BTreeMap::<u64, Pending>::new();
        let mut usage = Usage::default();
        let mut completed = false;
        while let Some(frame) = sse.next_frame(cancel).map_err(ProviderError::io)? {
            if frame.data == "[DONE]" {
                break;
            }
            let v: Value = serde_json::from_str(&frame.data)
                .map_err(|_| ProviderError::new("invalid Anthropic stream JSON"))?;
            let index = v["index"].as_u64().unwrap_or(0);
            match v["type"].as_str().or(frame.event.as_deref()).unwrap_or("") {
                "message_start" => update_usage(&mut usage, &v["message"]["usage"]),
                "content_block_start" => {
                    let b = &v["content_block"];
                    let block = match b["type"].as_str().unwrap_or("") {
                        "text" => {
                            let text = string(&b["text"]);
                            if !text.is_empty() {
                                on(&Event::TextDelta(text.clone()));
                            }
                            Block::Text { text }
                        }
                        "thinking" => {
                            let text = string(&b["thinking"]);
                            if !text.is_empty() {
                                on(&Event::ThinkingDelta(text.clone()));
                            }
                            Block::Thinking {
                                text,
                                signature: b["signature"].as_str().map(str::to_owned),
                                opaque: None,
                            }
                        }
                        "redacted_thinking" => Block::Thinking {
                            text: String::new(),
                            signature: None,
                            opaque: Some(b.clone()),
                        },
                        "tool_use" => {
                            let id = string(&b["id"]);
                            let name = string(&b["name"]);
                            on(&Event::ToolCallStart {
                                id: id.clone(),
                                name: name.clone(),
                            });
                            Block::ToolCall {
                                id,
                                name,
                                arguments: b["input"].clone(),
                            }
                        }
                        _ => continue,
                    };
                    blocks.insert(
                        index,
                        Pending {
                            block,
                            args: String::new(),
                        },
                    );
                }
                "content_block_delta" => {
                    let d = &v["delta"];
                    if let Some(p) = blocks.get_mut(&index) {
                        match (&mut p.block, d["type"].as_str().unwrap_or("")) {
                            (Block::Text { text }, "text_delta") => {
                                let delta = string(&d["text"]);
                                text.push_str(&delta);
                                on(&Event::TextDelta(delta));
                            }
                            (Block::Thinking { text, .. }, "thinking_delta") => {
                                let delta = string(&d["thinking"]);
                                text.push_str(&delta);
                                on(&Event::ThinkingDelta(delta));
                            }
                            (Block::Thinking { signature, .. }, "signature_delta") => signature
                                .get_or_insert_with(String::new)
                                .push_str(&string(&d["signature"])),
                            (Block::ToolCall { id, .. }, "input_json_delta") => {
                                let delta = string(&d["partial_json"]);
                                p.args.push_str(&delta);
                                on(&Event::ToolCallDelta {
                                    id: id.clone(),
                                    partial_json: delta,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                "message_delta" => {
                    update_usage(&mut usage, &v["usage"]);
                    message.stop_reason =
                        Some(match v["delta"]["stop_reason"].as_str().unwrap_or("") {
                            "tool_use" => StopReason::ToolUse,
                            "max_tokens" => StopReason::Length,
                            _ => StopReason::Stop,
                        });
                }
                "message_stop" => {
                    completed = true;
                    break;
                }
                "error" => return Err(ProviderError::stream_error(&v["error"])),
                _ => {}
            }
        }
        if !completed && !cancel.load(Ordering::Relaxed) {
            return Err(ProviderError::io(std::io::Error::from(
                std::io::ErrorKind::UnexpectedEof,
            )));
        }
        message.content = blocks
            .into_values()
            .map(|mut p| {
                if let Block::ToolCall { arguments, .. } = &mut p.block
                    && !p.args.is_empty()
                {
                    *arguments = serde_json::from_str(&p.args).unwrap_or(Value::String(p.args));
                }
                p.block
            })
            .collect();
        message.usage = Some(usage);
        message.stop_reason.get_or_insert(StopReason::Stop);
        Ok(finish(message, cancel, on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_budgets_and_output_capacity() {
        let provider = Anthropic::new(
            "anthropic/test".parse().unwrap(),
            "http://localhost",
            "fake",
        );
        let mut request = Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 8192,
            reasoning: None,
        };
        for level in [None, Some("none")] {
            request.reasoning = level.map(str::to_owned);
            let body = provider.payload(&request);
            assert!(body.get("thinking").is_none());
            assert_eq!(body["max_tokens"], 8192);
        }
        for (level, budget) in [
            ("minimal", 1024),
            ("low", 2048),
            ("medium", 8192),
            ("high", 24576),
            ("xhigh", 48000),
            ("4096", 4096),
        ] {
            request.reasoning = Some(level.into());
            let body = provider.payload(&request);
            assert_eq!(
                body["thinking"],
                json!({"type":"enabled","budget_tokens":budget})
            );
            assert_eq!(body["max_tokens"], budget + 8192);
        }
        request.max_tokens = 64000;
        assert_eq!(provider.payload(&request)["max_tokens"], 64000);
        request.reasoning = Some("adaptive".into());
        assert_eq!(
            provider.payload(&request)["thinking"],
            json!({"type":"adaptive"})
        );
    }

    #[test]
    fn malformed_opaque_user_content_does_not_panic_when_caching() {
        let model = "anthropic/test".parse().unwrap();
        let provider = Anthropic::new(model, "http://localhost", "fake");
        let mut message = Message::new(
            Role::User,
            vec![Block::Thinking {
                text: "".into(),
                signature: None,
                opaque: Some(json!("not an object")),
            }],
        );
        message.model = Some(provider.model.clone());
        let request = Request {
            system: "".into(),
            session_id: "".into(),
            messages: vec![message],
            tools: vec![],
            max_tokens: 10,
            reasoning: None,
        };
        assert!(provider.payload(&request).is_object());
    }
}
