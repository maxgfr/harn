use super::{
    Event, ModelRef, Provider, ProviderError, Request, StreamingClient, finish, http_post, sse::Sse,
};
use crate::message::{Block, Message, Replay, Role, StopReason, Usage, keep_thinking};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::BufReader,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Anthropic {
    model: ModelRef,
    base_url: String,
    http: StreamingClient,
    api_key: String,
    automatic_cache: bool,
    pub cache_ttl: crate::config::CacheTtl,
    /// Also send the key as a bearer token, as compatible third-party endpoints expect.
    pub bearer: bool,
}

fn adaptive(model: &str) -> bool {
    let id = model.strip_prefix("claude-").unwrap_or(model);
    if id.starts_with("fable-5") {
        return true;
    }
    [
        "opus-4-6",
        "opus-4-7",
        "opus-4-8",
        "opus-5",
        "sonnet-4-6",
        "sonnet-5",
        "haiku-5-5",
        "mythos",
    ]
    .iter()
    .any(|family| {
        id == *family
            || id
                .strip_prefix(family)
                .is_some_and(|suffix| suffix.starts_with('-'))
    })
}

/// Whether `id` is this very model, dated or not, and not a later version of it.
fn is(id: &str, model: &str) -> bool {
    id.strip_prefix(model).is_some_and(|rest| {
        rest.is_empty() || rest.strip_prefix('-').is_some_and(|date| date.len() == 8)
    })
}

fn legacy(model: &str) -> bool {
    let id = model.strip_prefix("claude-").unwrap_or(model);
    if id.starts_with("3-") || id.starts_with("2-") || id.starts_with("2.") {
        return true;
    }
    let mut parts = id.split('-');
    matches!(parts.next(), Some("opus" | "sonnet" | "haiku"))
        && parts.next() == Some("4")
        && parts.next().is_none_or(|n| {
            n.parse::<u32>()
                .is_ok_and(|v| v < 6 || (n.len() == 8 && n.starts_with("20")))
        })
}

impl Anthropic {
    pub fn new(model: ModelRef, base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            model,
            base_url: base_url.into(),
            http: StreamingClient::new(false),
            api_key: api_key.into(),
            automatic_cache: false,
            cache_ttl: Default::default(),
            bearer: false,
        }
    }

    fn payload(&self, req: &Request) -> Value {
        let cache = match self.cache_ttl {
            crate::config::CacheTtl::FiveMinutes => json!({"type":"ephemeral"}),
            crate::config::CacheTtl::OneHour => json!({"type":"ephemeral","ttl":"1h"}),
        };
        let mut messages: Vec<Value> = req.messages.iter().map(|m| {
            let blocks: Vec<Value> = m.content.iter().filter_map(|b| Some(match b {
                // A cancelled stream can leave blocks the API rejects on replay.
                Block::Text { text } if text.is_empty() => return None,
                Block::Text { text } => json!({"type":"text","text":text}),
                Block::Thinking { .. } if !keep_thinking(m,&self.model,"anthropic") => return None,
                Block::Thinking { opaque: Some(item), .. } if item["type"] == "thinking" && !item["signature"].is_string() => return None,
                Block::Thinking { opaque: Some(item), .. } => {
                    let mut item = item.clone();
                    if let Some(fields) = item.as_object_mut() {
                        fields.remove("cache_control");
                    }
                    item
                },
                Block::Thinking { text, signature: Some(sig), .. } => json!({"type":"thinking","thinking":text,"signature":sig}),
                Block::Thinking { .. } => return None,
                Block::ToolCall { id, name, arguments } => json!({"type":"tool_use","id":id,"name":name,"input":if arguments.is_object() { arguments.clone() } else { json!({}) }}),
                Block::ToolResult { call_id, content, is_error } => json!({"type":"tool_result","tool_use_id":call_id,"content":content,"is_error":is_error}),
                Block::Image { media_type, data } => json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}}),
            })).collect();
            json!({"role":if m.role == Role::Assistant {"assistant"} else {"user"}, "content":blocks})
        }).filter(|m| m["content"].as_array().is_some_and(|a| !a.is_empty())).collect();
        let mut body = json!({"model":self.model.model,"max_tokens":req.max_tokens,"stream":true});
        if self.automatic_cache {
            body["cache_control"] = cache.clone();
        } else if let Some(last) = messages
            .iter_mut()
            .rev()
            .filter_map(|m| m["content"].as_array_mut())
            .flat_map(|blocks| blocks.iter_mut().rev())
            .find(|b| {
                matches!(b["type"].as_str(), Some("tool_use" | "tool_result"))
                    || (b["type"] == "text" && b["text"].as_str().is_some_and(|s| !s.is_empty()))
            })
        {
            last["cache_control"] = cache.clone();
        }
        body["messages"] = Value::Array(messages);
        if !req.system.is_empty() {
            body["system"] = json!([{"type":"text","text":req.system,"cache_control":cache}]);
        }
        if !req.tools.is_empty() {
            let mut tools: Vec<_> = req.tools.iter().map(|t| json!({"name":t.name,"description":t.description,"input_schema":t.parameters,"eager_input_streaming":true})).collect();
            if let Some(last) = tools.last_mut() {
                last["cache_control"] = cache.clone();
            }
            body["tools"] = Value::Array(tools);
        }
        let model = &self.model.model;
        let effort = req.reasoning.as_deref();
        if adaptive(model) {
            let id = model.strip_prefix("claude-").unwrap_or(model);
            let off = effort == Some("none");
            if off && is(id, "sonnet-5-5") {
                body["thinking"] = json!({"type":"between_tools"});
            } else if off
                && ["opus-5", "sonnet-5", "haiku-5-5"]
                    .iter()
                    .any(|m| is(id, m))
            {
                // These run adaptive thinking when the field is omitted.
                body["thinking"] = json!({"type":"disabled"});
                if is(id, "opus-5") {
                    // Disabled thinking is rejected above high effort.
                    body["output_config"] = json!({"effort":"high"});
                }
            } else if off && ["opus-4-", "sonnet-4-"].iter().any(|m| id.starts_with(m)) {
                // These do not think when the field is omitted.
            } else {
                body["thinking"] = json!({"type":"adaptive","display":"summarized"});
                if self.base_url.starts_with("https://api.anthropic.com") {
                    // A thinking block is valid only after the exact prompt and
                    // messages that led to it, and harn lets the context be
                    // edited. Let the API leave out the blocks that no longer
                    // match instead of refusing the request.
                    body["thinking"]["block_binding"] =
                        json!({"prefix_mismatch_behavior":"drop_block"});
                }
                match effort {
                    // Every other model always thinks: ask for the least.
                    Some("none" | "minimal") => body["output_config"] = json!({"effort":"low"}),
                    Some(level @ ("low" | "medium" | "high" | "xhigh" | "max")) => {
                        body["output_config"] = json!({"effort":level});
                    }
                    _ => {}
                }
            }
        } else if legacy(model)
            && req.max_tokens > 1024
            && let Some(level) = effort
        {
            let budget = match level {
                "minimal" => Some(1024),
                "low" => Some(2048),
                "medium" => Some(8192),
                "high" => Some(24576),
                "xhigh" | "max" => Some(48000),
                n => n.parse::<u32>().ok(),
            };
            if let Some(n) = budget {
                body["thinking"] =
                    json!({"type":"enabled","budget_tokens":n.clamp(1024,req.max_tokens-1)});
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

/// Usage stays unknown, not zero, with a server that never reports it.
fn update_usage(usage: &mut Option<Usage>, value: &Value) {
    let field = |name| value[name].as_u64();
    let update = |target: &mut u64, n: Option<u64>| *target = n.unwrap_or(*target);
    let (input, output) = (field("input_tokens"), field("output_tokens"));
    if input.is_some() || output.is_some() {
        let usage = usage.get_or_insert_default();
        update(&mut usage.input, input);
        update(&mut usage.output, output);
        update(&mut usage.cache_read, field("cache_read_input_tokens"));
        update(&mut usage.cache_write, field("cache_creation_input_tokens"));
    }
}

impl Provider for Anthropic {
    fn automatic_cache(&mut self, enabled: bool) {
        self.automatic_cache = enabled;
    }
    fn long_cache_write(&self) -> bool {
        self.cache_ttl == crate::config::CacheTtl::OneHour
    }
    fn default_max_tokens(&self) -> u32 {
        if adaptive(&self.model.model) {
            64000
        } else if ["sonnet-4", "haiku-4-5", "opus-4", "3-7-sonnet"]
            .iter()
            .any(|family| {
                self.model
                    .model
                    .trim_start_matches("claude-")
                    .starts_with(family)
            })
        {
            32000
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
            let base = self.base_url.trim_end_matches('/');
            let url = if base.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            };
            let bearer = format!("Bearer {}", self.api_key);
            let mut headers = vec![
                ("x-api-key", self.api_key.as_str()),
                ("anthropic-version", "2023-06-01"),
            ];
            if self.bearer {
                headers.push(("authorization", &bearer));
            }
            let payload = self.payload(req);
            if !payload["thinking"]["block_binding"].is_null() {
                headers.push(("anthropic-beta", "thinking-binding-controls-2026-08-01"));
            }
            let body = http_post(agent, &url, &headers, &payload.to_string())?;
            let mut sse = Sse::new(BufReader::new(body.into_reader()));
            message.replay = Some(Replay {
                api: "anthropic".into(),
                ..Default::default()
            });
            let mut blocks = BTreeMap::<u64, Pending>::new();
            let mut usage = None;
            let mut read = || {
                let mut completed = false;
                while let Some(frame) = sse.next_frame(cancel).map_err(ProviderError::io)? {
                    if frame.data == "[DONE]" {
                        break;
                    }
                    let v: Value = serde_json::from_str(&frame.data)
                        .map_err(|_| ProviderError::new("invalid Anthropic stream JSON"))?;
                    let index = super::item_index(v["index"].as_u64().unwrap_or(0))?;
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
                                        opaque: Some(b.clone()),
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
                                    (Block::Thinking { signature, .. }, "signature_delta") => {
                                        signature
                                            .get_or_insert_with(String::new)
                                            .push_str(&string(&d["signature"]))
                                    }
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
                                    "end_turn" | "stop_sequence" => StopReason::Stop,
                                    "refusal" => {
                                        let d = v["delta"]
                                            .get("stop_details")
                                            .unwrap_or(&v["stop_details"]);
                                        return Err(ProviderError::new(format!(
                                            "Anthropic refusal{}{}",
                                            d["category"]
                                                .as_str()
                                                .map(|s| format!(" ({s})"))
                                                .unwrap_or_default(),
                                            d["explanation"]
                                                .as_str()
                                                .map(|s| format!(": {s}"))
                                                .unwrap_or_default()
                                        ))
                                        .with_usage(usage));
                                    }
                                    reason => {
                                        return Err(ProviderError::new(format!(
                                            "Anthropic stopped: {reason}"
                                        ))
                                        .with_usage(usage));
                                    }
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
                Ok(completed)
            };
            // The input is billed once the answer starts, whatever becomes of it.
            let completed = read().map_err(|e: ProviderError| match e.usage {
                Some(_) => e,
                None => e.with_usage(usage),
            })?;
            if !completed && !cancel.load(Ordering::Relaxed) {
                return Err(ProviderError::io(std::io::Error::from(
                    std::io::ErrorKind::UnexpectedEof,
                ))
                .with_usage(usage));
            }
            if completed {
                sse.finish();
            }
            message.content = blocks
                .into_values()
                .map(|mut p| {
                    if let Block::ToolCall { arguments, .. } = &mut p.block
                        && !p.args.is_empty()
                    {
                        *arguments = serde_json::from_str(&p.args).unwrap_or(Value::String(p.args));
                    }
                    if let Block::Thinking {
                        text,
                        signature,
                        opaque: Some(raw),
                    } = &mut p.block
                        && raw["type"] == "thinking"
                    {
                        if raw.get("thinking").is_some() || !text.is_empty() {
                            raw["thinking"] = json!(text);
                        }
                        if let Some(sig) = signature {
                            raw["signature"] = json!(sig);
                        }
                    }
                    p.block
                })
                .collect();
            message.usage = usage;
            if message.stop_reason.is_none() && !cancel.load(Ordering::Relaxed) {
                return Err(ProviderError::new("missing Anthropic stop reason"));
            }
            Ok(finish(message, cancel, on))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_budgets_and_output_capacity() {
        let mut req = Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 8192,
            reasoning: Some("high".into()),
        };
        let provider = |name: &str| {
            Anthropic::new(format!("anthropic/claude-{name}").parse().unwrap(), "", "")
        };
        assert_eq!(
            provider("haiku-4-5").payload(&req)["thinking"]["budget_tokens"],
            8191
        );
        assert!(provider("unknown").payload(&req).get("thinking").is_none());
        for family in [
            "opus-4-6",
            "opus-4-7",
            "opus-4-8",
            "opus-5",
            "opus-5-20260601",
            "opus-5-5",
            "opus-5-6",
            "sonnet-4-6",
            "sonnet-5",
            "sonnet-5-5",
            "sonnet-5-6",
            "haiku-5-5",
            "fable-5-v2",
            "mythos-preview",
        ] {
            let p = provider(family);
            assert_eq!(p.default_max_tokens(), 64000);
            req.reasoning = None;
            let default = p.payload(&req);
            assert_eq!(default["thinking"]["type"], "adaptive");
            assert!(default.get("output_config").is_none());
            req.reasoning = Some("minimal".into());
            let body = p.payload(&req);
            assert_eq!(
                body["thinking"],
                json!({"type":"adaptive","display":"summarized"})
            );
            assert_eq!(body["output_config"]["effort"], "low");
            req.reasoning = Some("none".into());
            let body = p.payload(&req);
            let always = matches!(
                family,
                "opus-5-5" | "opus-5-6" | "sonnet-5-6" | "fable-5-v2" | "mythos-preview"
            );
            let opus_5 = matches!(family, "opus-5" | "opus-5-20260601");
            let disabled = opus_5 || matches!(family, "sonnet-5" | "haiku-5-5");
            assert_eq!(
                body["output_config"]["effort"],
                if always {
                    json!("low")
                } else if opus_5 {
                    json!("high")
                } else {
                    Value::Null
                }
            );
            assert_eq!(
                body["thinking"],
                if family == "sonnet-5-5" {
                    json!({"type":"between_tools"})
                } else if disabled {
                    json!({"type":"disabled"})
                } else if always {
                    json!({"type":"adaptive","display":"summarized"})
                } else {
                    Value::Null
                }
            );
        }
    }

    #[test]
    fn stale_thinking_is_dropped_by_the_official_api() {
        let req = |level: Option<&str>| Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 8192,
            reasoning: level.map(str::to_owned),
        };
        let binding = |model: &str, base: &str, level| {
            let p = Anthropic::new(format!("anthropic/{model}").parse().unwrap(), base, "");
            p.payload(&req(level))["thinking"]["block_binding"].clone()
        };
        let official = "https://api.anthropic.com";
        for level in [None, Some("none"), Some("high")] {
            assert_eq!(
                binding("claude-opus-5-6", official, level),
                json!({"prefix_mismatch_behavior":"drop_block"})
            );
        }
        // The field is refused without adaptive thinking.
        for model in ["claude-sonnet-5-5", "claude-opus-5", "claude-opus-4-8"] {
            assert!(binding(model, official, Some("none")).is_null());
        }
        assert!(binding("claude-haiku-4-5", official, Some("high")).is_null());
        // Compatible servers may not know it.
        assert!(binding("claude-opus-5-6", "https://gateway.example", None).is_null());
    }

    #[test]
    fn unprefixed_mythos_is_adaptive_and_always_thinks() {
        let p = Anthropic::new("anthropic/mythos-preview".parse().unwrap(), "", "");
        let mut req = Request {
            system: String::new(),
            session_id: String::new(),
            messages: vec![],
            tools: vec![],
            max_tokens: 32000,
            reasoning: None,
        };
        assert_eq!(p.payload(&req)["thinking"]["type"], "adaptive");
        req.reasoning = Some("none".into());
        assert_eq!(p.payload(&req)["output_config"]["effort"], "low");
    }

    #[test]
    fn replays_empty_signed_block_verbatim_across_anthropic_models() {
        let original: ModelRef = "internal/old".parse().unwrap();
        let mut m = Message::assistant(&original);
        m.replay = Some(Replay {
            api: "anthropic".into(),
            ..Default::default()
        });
        let wire = json!({"type":"thinking","thinking":"","signature":"signed","extra":"original"});
        m.content.push(Block::Thinking {
            text: String::new(),
            signature: Some("signed".into()),
            opaque: Some(wire.clone()),
        });
        let req = Request {
            system: String::new(),
            session_id: String::new(),
            tools: vec![],
            messages: vec![m],
            max_tokens: 1024,
            reasoning: None,
        };
        let provider = Anthropic::new("other/new".parse().unwrap(), "", "");
        assert_eq!(provider.payload(&req)["messages"][0]["content"][0], wire);
        assert_eq!(req.messages[0].model.as_ref(), Some(&original));
    }

    #[test]
    fn last_eligible_assistant_block_receives_the_moving_breakpoint() {
        let model: ModelRef = "anthropic/test".parse().unwrap();
        let mut assistant = Message::assistant(&model);
        assistant.content = vec![
            Block::Text {
                text: "valid".into(),
            },
            Block::Text {
                text: String::new(),
            },
            Block::Thinking {
                text: String::new(),
                signature: None,
                opaque: Some(json!({
                    "type":"redacted_thinking","data":"opaque","cache_control":{"type":"ephemeral"}
                })),
            },
        ];
        let req = Request {
            system: String::new(),
            messages: vec![Message::text(Role::User, "first"), assistant],
            tools: vec![],
            session_id: String::new(),
            max_tokens: 1024,
            reasoning: None,
        };
        let body = Anthropic::new(model, "", "").payload(&req);
        assert!(
            body["messages"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        let blocks = &body["messages"][1]["content"];
        assert_eq!(blocks[0]["cache_control"]["type"], "ephemeral");
        assert!(blocks[1].get("cache_control").is_none());
        assert!(blocks[2].get("cache_control").is_none());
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

    #[test]
    fn cancelled_partial_blocks_are_not_replayed() {
        let model: crate::provider::ModelRef = "anthropic/test".parse().unwrap();
        let mut assistant = Message::assistant(&model);
        assistant.stop_reason = Some(crate::message::StopReason::Aborted);
        assistant.content = vec![
            Block::Thinking {
                text: "Let me think".into(),
                signature: None,
                opaque: Some(json!({"type":"thinking","thinking":"Let me think"})),
            },
            Block::Text {
                text: String::new(),
            },
        ];
        let req = Request {
            system: String::new(),
            messages: vec![
                Message::text(Role::User, "first"),
                assistant,
                Message::text(Role::User, "again"),
            ],
            tools: vec![],
            session_id: String::new(),
            max_tokens: 1024,
            reasoning: None,
        };
        let body = Anthropic::new(model, "", "").payload(&req);
        let messages = body["messages"].as_array().unwrap();
        assert!(messages.iter().all(|m| m["role"] == "user"), "{body}");
    }

    #[test]
    fn user_images_are_base64_sources() {
        let provider = Anthropic::new("anthropic/test".parse().unwrap(), "", "");
        let body = provider.payload(&Request {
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
        assert_eq!(
            body["messages"][0]["content"][1]["source"],
            json!({"type":"base64","media_type":"image/png","data":"AAAA"})
        );
    }
}
