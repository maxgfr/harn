use crate::{
    agent::AgentEvent,
    config::ClaudeCodeConfig,
    message::{Block, Message, StopReason, Usage},
    provider::{Event, ModelRef, ProviderError},
    tools::{end_group, kill_group},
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
    /// Effort level for `--effort`; Claude Code chooses when unset.
    pub effort: Option<String>,
    /// What the next prompt may cost, for `--max-budget-usd`.
    pub budget_usd: Option<f64>,
    /// What a failed prompt used and answered before it failed.
    pub(crate) failed: Option<Box<Turn>>,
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
            effort: None,
            budget_usd: None,
            failed: None,
            warned: false,
        }
    }

    pub fn with_bin(mut self, bin: impl Into<std::ffi::OsString>) -> Self {
        self.bin = bin.into();
        self
    }

    pub fn summarize(
        &mut self,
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
        backend.effort = self.effort.clone();
        backend.budget_usd = self.budget_usd;
        let result = backend.prompt(model, cwd, text, cancel, on);
        self.failed = backend.failed;
        result
    }

    pub fn prompt(
        &mut self,
        model: &ModelRef,
        cwd: &Path,
        prompt: &str,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Turn, ProviderError> {
        self.failed = None;
        if !std::mem::replace(&mut self.warned, true) {
            if !self.strip_api_key && std::env::var_os("ANTHROPIC_API_KEY").is_some() {
                eprintln!(
                    "Warning: claude may bill ANTHROPIC_API_KEY instead of your subscription; use --claude-strip-api-key to remove it from the child environment."
                );
            }
            if redirected() {
                eprintln!("Warning: {REDIRECTED}.");
            }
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
        ]);
        if let Some(level) = &self.effort {
            let level = match level.as_str() {
                "none" | "minimal" => "low",
                level => level,
            };
            cmd.args(["--effort", level]);
        }
        cmd.args(&self.config.args)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(id) = &self.session_id {
            cmd.args(["--resume", id]);
        }
        if let Some(usd) = self.budget_usd {
            cmd.args(["--max-budget-usd", &usd.to_string()]);
        }
        if self.strip_api_key {
            cmd.env_remove("ANTHROPIC_API_KEY");
        }
        // It names the server this run follows, not one for what Claude starts.
        cmd.env_remove("HARN_PARENT");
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
        if result.is_err() || cancel.load(Ordering::Relaxed) {
            end_group(&mut child);
        } else {
            kill_group(pid);
        }
        let status = child
            .wait()
            .map_err(|_| error("could not wait for claude"))?;
        let cancelled = cancel.load(Ordering::Relaxed);
        let failure = match result {
            Err(e) => Some(e),
            Ok(tail) if !cancelled && (!status.success() || !state.completed) => {
                Some(error(format!(
                    "claude CLI exited without a successful result: {}",
                    String::from_utf8_lossy(&tail).trim()
                )))
            }
            Ok(_) => None,
        };
        let mut message = Message::assistant(model);
        // Shown, but cut off before the CLI repeated it as a message.
        if !state.live_text.is_empty() {
            state.text = state.live_text;
        }
        state.answers.push(state.text);
        state.answers.retain(|text| !text.is_empty());
        if !state.answers.is_empty() {
            let text = state.answers.join("\n\n");
            message.content.push(Block::Text { text });
        }
        message.usage = state.usage;
        message.stop_reason = Some(if failure.is_some() {
            StopReason::Error
        } else if cancelled {
            StopReason::Aborted
        } else {
            StopReason::Stop
        });
        if let Some(e) = failure {
            if !message.content.is_empty() {
                on(AgentEvent::Provider(Event::Done(message.clone())));
            }
            // A prompt refused before it ran, such as without a login, used nothing.
            // Without a total, what it used still counts, at an unknown cost.
            let answered = message.usage.is_some_and(|u| u.output > 0);
            if answered || state.cost.is_some_and(|cost| cost > 0.0) {
                let cost = state.cost;
                self.failed = Some(Box::new(Turn { message, cost }));
            }
            return Err(e);
        }
        on(AgentEvent::Provider(Event::Done(message.clone())));
        Ok(Turn {
            message,
            cost: state.cost,
        })
    }
}

pub const REDIRECTED: &str = "ANTHROPIC_BASE_URL is set, so claude sends its requests there instead of using your Claude plan";

/// Whether the environment sends Claude Code to another server.
pub fn redirected() -> bool {
    std::env::var("ANTHROPIC_BASE_URL").is_ok_and(|url| {
        let url = url.trim().trim_end_matches('/');
        !url.is_empty() && url != "https://api.anthropic.com"
    })
}

#[derive(Default)]
struct Stream {
    /// Answers of the turns before the current one. Background work that ends
    /// after an answer starts another turn.
    answers: Vec<String>,
    /// The next text belongs to another answer than the text shown before.
    separate: bool,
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
        if std::mem::take(&mut self.separate) {
            on(AgentEvent::Provider(Event::TextDelta("\n\n".into())));
        }
        on(AgentEvent::Provider(Event::TextDelta(text.into())));
    }

    fn event(&mut self, v: &Value, on: &mut dyn FnMut(AgentEvent)) -> Result<(), ProviderError> {
        let parent = v["parent_tool_use_id"].as_str().unwrap_or("");
        if parent.is_empty() && matches!(v["type"].as_str(), Some("stream_event" | "assistant")) {
            // Another turn began. It needs a result of its own.
            self.completed = false;
        }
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
                // Usage is for one turn, the cost for the whole conversation.
                let u = &v["usage"];
                let usage = self.usage.get_or_insert_default();
                *usage += Usage {
                    input: u["input_tokens"].as_u64().unwrap_or(0),
                    output: u["output_tokens"].as_u64().unwrap_or(0),
                    cache_read: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
                    cache_write: u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
                };
                self.cost = v["total_cost_usd"].as_f64().or(self.cost);
                if v["is_error"] == true || v["subtype"] != "success" {
                    let msg = v["errors"]
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                        .or(v["result"].as_str())
                        .unwrap_or("claude CLI reported an error");
                    return Err(error(msg));
                }
                if let Some(text) = v["result"].as_str().filter(|s| !s.is_empty()) {
                    if self.text != text && self.live_text != text {
                        self.text(text, on);
                    }
                    self.text = text.into();
                } else if !self.live_text.is_empty() {
                    self.text = std::mem::take(&mut self.live_text);
                }
                self.live_text.clear();
                self.separate |= !self.text.is_empty();
                self.answers.push(std::mem::take(&mut self.text));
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
