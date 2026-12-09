use crate::{
    agent::AgentEvent,
    config::ClaudeCodeConfig,
    message::{Block, Message, StopReason, Usage},
    provider::{Event, ModelRef, ProviderError},
    tools::kill_group,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};
mod pipes;

pub struct ClaudeCode {
    bin: std::ffi::OsString,
    config: ClaudeCodeConfig,
    strip_api_key: bool,
    pub session_id: Option<String>,
    warned: bool,
}

pub struct Turn {
    pub message: Message,
    pub cost: Option<f64>,
}

fn error(msg: impl Into<String>) -> ProviderError {
    let mut msg = msg.into();
    // CLI diagnostics can include an API key supplied by the caller. Never echo it.
    for name in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "OPENROUTER_API_KEY"] {
        if let Ok(key) = std::env::var(name)
            && !key.is_empty()
        {
            msg = msg.replace(&key, "[redacted]");
        }
    }
    ProviderError::new(msg)
}

impl ClaudeCode {
    pub fn new(config: ClaudeCodeConfig, strip_api_key: bool) -> Self {
        Self {
            bin: std::env::var_os("HARN_CLAUDE_BIN").unwrap_or_else(|| "claude".into()),
            config,
            strip_api_key,
            session_id: None,
            warned: false,
        }
    }

    pub fn with_bin(mut self, bin: impl Into<std::ffi::OsString>) -> Self {
        self.bin = bin.into();
        self
    }

    pub fn summarize(
        &self,
        model: &ModelRef,
        cwd: &Path,
        text: &str,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Turn, ProviderError> {
        // Run a fresh CLI conversation, with no configured extra arguments or tools.
        let mut backend = Self::new(
            ClaudeCodeConfig {
                permission_mode: "plan".into(),
                args: vec!["--tools".into(), "".into(), "--strict-mcp-config".into()],
            },
            self.strip_api_key,
        )
        .with_bin(self.bin.clone());
        backend.prompt(model, cwd, text, cancel, on)
    }

    pub fn prompt(
        &mut self,
        model: &ModelRef,
        cwd: &Path,
        prompt: &str,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Turn, ProviderError> {
        if !self.warned && !self.strip_api_key && std::env::var_os("ANTHROPIC_API_KEY").is_some() {
            eprintln!(
                "Warning: claude may bill ANTHROPIC_API_KEY instead of your subscription; use --claude-strip-api-key to remove it from the child environment."
            );
            self.warned = true;
        }
        for arg in &self.config.args {
            let name = arg.split('=').next().unwrap_or(arg);
            if matches!(
                name,
                "--permission-mode"
                    | "--dangerously-skip-permissions"
                    | "--allow-dangerously-skip-permissions"
                    | "--model"
                    | "--output-format"
                    | "--input-format"
                    | "--include-partial-messages"
                    | "--verbose"
                    | "--print"
                    | "--resume"
                    | "--continue"
                    | "--session-id"
                    | "--fork-session"
                    | "--"
            ) || (name.starts_with('-')
                && !name.starts_with("--")
                && name[1..].contains(['p', 'r', 'c']))
            {
                return Err(error(format!(
                    "claude_code.args conflicts with a harn-managed flag: {name}"
                )));
            }
        }
        let mut cmd = Command::new(&self.bin);
        cmd.args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--model",
            &model.model,
            "--permission-mode",
            &self.config.permission_mode,
        ])
        .args(&self.config.args)
        .current_dir(cwd)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        if let Some(id) = &self.session_id {
            cmd.args(["--resume", id]);
        }
        if self.strip_api_key {
            cmd.env_remove("ANTHROPIC_API_KEY");
        }
        let mut child = cmd
            .spawn()
            .map_err(|_| error("could not start claude CLI"))?;
        let pid = child.id();
        let mut state = Stream::default();
        let result = pipes::run(&mut child, prompt, cancel, |v| {
            if v["parent_tool_use_id"].is_null()
                && (v["type"] == "result" || (v["type"] == "system" && v["subtype"] == "init"))
                && let Some(id) = v["session_id"].as_str()
            {
                self.session_id = Some(id.into());
            }
            state.event(v, on)?;
            Ok(state.completed)
        });
        kill_group(pid);
        if result.is_err() || cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
        }
        let status = child
            .wait()
            .map_err(|_| error("could not wait for claude"))?;
        let tail = result?;
        if !cancel.load(Ordering::Relaxed) && (!status.success() || !state.completed) {
            return Err(error(format!(
                "claude CLI exited without a successful result: {}",
                String::from_utf8_lossy(&tail).trim()
            )));
        }
        let mut message = Message::assistant(model);
        if !state.text.is_empty() {
            message.content.push(Block::Text { text: state.text });
        }
        message.usage = state.usage;
        message.stop_reason = Some(if cancel.load(Ordering::Relaxed) {
            StopReason::Aborted
        } else {
            StopReason::Stop
        });
        on(AgentEvent::Provider(Event::Done(message.clone())));
        Ok(Turn {
            message,
            cost: state.cost,
        })
    }
}

#[derive(Default)]
struct Stream {
    text: String,
    live_text: String,
    partial: HashMap<String, HashSet<u64>>,
    tools: HashSet<String>,
    usage: Option<Usage>,
    cost: Option<f64>,
    completed: bool,
}

impl Stream {
    fn text(&mut self, text: &str, on: &mut dyn FnMut(AgentEvent)) {
        on(AgentEvent::Provider(Event::TextDelta(text.into())));
    }

    fn event(&mut self, v: &Value, on: &mut dyn FnMut(AgentEvent)) -> Result<(), ProviderError> {
        let parent = v["parent_tool_use_id"].as_str().unwrap_or("");
        match v["type"].as_str() {
            Some("stream_event") => {
                let e = &v["event"];
                match e["type"].as_str() {
                    Some("message_start") => {
                        self.partial.remove(parent);
                        if parent.is_empty() {
                            self.live_text.clear();
                        }
                    }
                    Some("content_block_delta") if e["delta"]["type"] == "text_delta" => {
                        if let Some(text) = e["delta"]["text"].as_str() {
                            self.partial
                                .entry(parent.to_owned())
                                .or_default()
                                .insert(e["index"].as_u64().unwrap_or(0));
                            if parent.is_empty() {
                                self.live_text.push_str(text);
                            }
                            self.text(text, on);
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                if let Some(blocks) = v["message"]["content"].as_array() {
                    if parent.is_empty() {
                        let text: String = blocks
                            .iter()
                            .filter(|b| b["type"] == "text")
                            .filter_map(|b| b["text"].as_str())
                            .collect();
                        if !text.is_empty() {
                            self.text = text;
                            self.live_text.clear();
                        }
                    }
                    let streamed = self.partial.remove(parent).unwrap_or_default();
                    for (i, b) in blocks.iter().enumerate() {
                        match b["type"].as_str() {
                            Some("text") if !streamed.contains(&(i as u64)) => {
                                if let Some(text) = b["text"].as_str() {
                                    self.text(text, on);
                                }
                            }
                            Some("tool_use") => {
                                let id = b["id"].as_str().unwrap_or("");
                                if self.tools.insert(id.into()) {
                                    on(AgentEvent::ToolStart {
                                        id: id.into(),
                                        name: b["name"].as_str().unwrap_or("").into(),
                                        args: b["input"].clone(),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some("user") => {
                if let Some(blocks) = v["message"]["content"].as_array() {
                    for b in blocks.iter().filter(|b| b["type"] == "tool_result") {
                        let content = &b["content"];
                        let output = content
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| content.to_string());
                        on(AgentEvent::ToolEnd {
                            id: b["tool_use_id"].as_str().unwrap_or("").into(),
                            output,
                            is_error: b["is_error"].as_bool().unwrap_or(false),
                        });
                    }
                }
            }
            Some("result") if parent.is_empty() => {
                if v["is_error"] == true || v["subtype"] != "success" {
                    let msg = v["errors"]
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                        .or(v["result"].as_str())
                        .unwrap_or("claude CLI reported an error");
                    return Err(error(msg));
                }
                let u = &v["usage"];
                self.usage = Some(Usage {
                    input: u["input_tokens"].as_u64().unwrap_or(0),
                    output: u["output_tokens"].as_u64().unwrap_or(0),
                    cache_read: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
                    cache_write: u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
                });
                self.cost = v["total_cost_usd"].as_f64();
                if let Some(text) = v["result"].as_str().filter(|s| !s.is_empty()) {
                    if self.text != text && self.live_text != text {
                        self.text(text, on);
                    }
                    self.text = text.into();
                } else if !self.live_text.is_empty() {
                    self.text = std::mem::take(&mut self.live_text);
                }
                self.completed = true;
            }
            Some("error") => {
                return Err(error(
                    v["message"]
                        .as_str()
                        .or(v["error"]["message"].as_str())
                        .unwrap_or("claude CLI reported an error"),
                ));
            }
            _ => {}
        }
        Ok(())
    }
}
