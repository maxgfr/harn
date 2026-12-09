use crate::{
    agent::AgentEvent,
    config::ClaudeCodeConfig,
    message::{Block, Message, StopReason, Usage},
    provider::{Event, ModelRef, ProviderError},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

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

fn kill_group(pid: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let mut state = Stream::default();
        let result = thread::scope(|scope| {
            let diagnostics = scope.spawn(move || {
                let mut tail = Vec::new();
                let mut chunk = [0; 4096];
                while let Ok(n) = stderr.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    tail.extend_from_slice(&chunk[..n]);
                    if tail.len() > 4096 {
                        tail.drain(..tail.len() - 4096);
                    }
                }
                tail
            });
            let input = scope.spawn(move || stdin.write_all(prompt.as_bytes()));
            let (tx, rx) = mpsc::sync_channel(32);
            let reader = scope.spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            let result = loop {
                if cancel.load(Ordering::Relaxed) {
                    break Ok(());
                }
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Ok(line)) => {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let v = match serde_json::from_str::<Value>(&line) {
                            Ok(v) => v,
                            Err(_) => break Err(error("invalid claude stream-json event")),
                        };
                        if (v["type"] == "result"
                            || (v["type"] == "system" && v["subtype"] == "init"))
                            && let Some(id) = v["session_id"].as_str()
                        {
                            self.session_id = Some(id.into());
                        }
                        if let Err(e) = state.event(&v, on) {
                            break Err(e);
                        }
                    }
                    Ok(Err(_)) => break Err(error("could not read claude output")),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
                }
            };
            drop(rx);
            if result.is_err() || cancel.load(Ordering::Relaxed) {
                kill_group(pid);
            }
            // Keep checking cancellation until the child actually exits.
            let status = loop {
                match child.try_wait() {
                    Ok(Some(s)) => break Ok(s),
                    Ok(None) => {
                        if cancel.load(Ordering::Relaxed) {
                            kill_group(pid);
                        }
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(_) => {
                        kill_group(pid);
                        break Err(error("could not wait for claude"));
                    }
                }
            };
            let _ = reader.join();
            let written = input
                .join()
                .map_err(|_| error("could not send prompt to claude"))?;
            let tail = diagnostics.join().unwrap_or_default();
            let tail = String::from_utf8_lossy(&tail);
            let detail = |message: &str| {
                if tail.trim().is_empty() {
                    error(message)
                } else {
                    error(format!("{message}: {}", tail.trim()))
                }
            };
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            if !status?.success() || !state.completed {
                let reason = result
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "claude CLI exited without a successful result".into());
                return Err(detail(&reason));
            }
            result?;
            written.map_err(|_| error("could not send prompt to claude"))?;
            Ok(())
        });
        result?;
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
    partial: HashSet<u64>,
    tools: HashSet<String>,
    usage: Option<Usage>,
    cost: Option<f64>,
    completed: bool,
}

impl Stream {
    fn text(&mut self, text: &str, on: &mut dyn FnMut(AgentEvent)) {
        self.text.push_str(text);
        on(AgentEvent::Provider(Event::TextDelta(text.into())));
    }

    fn event(&mut self, v: &Value, on: &mut dyn FnMut(AgentEvent)) -> Result<(), ProviderError> {
        match v["type"].as_str() {
            Some("stream_event") => {
                let e = &v["event"];
                match e["type"].as_str() {
                    Some("message_start") => self.partial.clear(),
                    Some("content_block_delta") if e["delta"]["type"] == "text_delta" => {
                        if let Some(text) = e["delta"]["text"].as_str() {
                            self.partial.insert(e["index"].as_u64().unwrap_or(0));
                            self.text(text, on);
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                if let Some(blocks) = v["message"]["content"].as_array() {
                    for (i, b) in blocks.iter().enumerate() {
                        match b["type"].as_str() {
                            Some("text") if !self.partial.contains(&(i as u64)) => {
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
                self.partial.clear();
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
            Some("result") => {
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
                if self.text.is_empty()
                    && let Some(text) = v["result"].as_str()
                {
                    self.text(text, on);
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
