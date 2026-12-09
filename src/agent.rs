use crate::{
    backend::Backend,
    context,
    message::{Block, Message, Role, StopReason, Usage, for_model},
    provider::{Event, ModelRef, Provider, ProviderError, Request, with_retry},
    tools::{Tool, ToolCtx, ToolOutput},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum AgentEvent {
    Provider(Event),
    ToolStart {
        id: String,
        name: String,
        args: Value,
    },
    ToolEnd {
        id: String,
        output: String,
        is_error: bool,
    },
    TurnEnd {
        turn: usize,
        usage: Usage,
        cumulative: Usage,
        context_tokens: u64,
        status: String,
    },
    Error(String),
}

pub struct Agent {
    pub backend: Backend,
    pub session_id: String,
    pub model: ModelRef,
    pub tools: Vec<Box<dyn Tool>>,
    pub system: String,
    pub messages: Vec<Message>,
    pub cwd: PathBuf,
    pub max_turns: usize,
    pub cancel: Arc<AtomicBool>,
    pub max_tokens: u32,
    pub reasoning: Option<String>,
    pub tool_ctx: ToolCtx,
}

fn compact(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

fn cancelled_tool_result(call_id: String) -> Block {
    Block::ToolResult {
        call_id,
        content: "[harn] cancelled".into(),
        is_error: true,
    }
}

impl Agent {
    pub fn new(
        provider: Box<dyn Provider>,
        model: ModelRef,
        tools: Vec<Box<dyn Tool>>,
        cwd: PathBuf,
    ) -> Self {
        Self::with_backend(Backend::Native(provider), model, tools, cwd)
    }

    pub fn with_backend(
        backend: Backend,
        model: ModelRef,
        tools: Vec<Box<dyn Tool>>,
        cwd: PathBuf,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let tool_ctx = ToolCtx::new(cwd.clone(), cancel.clone());
        let session_id = tool_ctx
            .spool_dir
            .file_name()
            .expect("session spool directory")
            .to_string_lossy()
            .into_owned();
        Self {
            backend,
            session_id,
            model,
            tools,
            system: context::system_prompt(&cwd),
            messages: vec![],
            tool_ctx,
            cwd,
            max_turns: 100,
            cancel,
            max_tokens: 8192,
            reasoning: None,
        }
    }

    pub fn prompt(
        &mut self,
        text: impl Into<String>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        let text = text.into();
        self.messages.push(Message::text(Role::User, &text));
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let provider = match &mut self.backend {
            Backend::Native(provider) => provider,
            Backend::ClaudeCode(backend) => {
                let turn = match backend.prompt(&self.model, &self.cwd, &text, &self.cancel, on) {
                    Ok(turn) => turn,
                    Err(e) => {
                        on(AgentEvent::Error(e.to_string()));
                        return Err(e);
                    }
                };
                let usage = turn.message.usage.unwrap_or_default();
                self.messages.push(turn.message);
                let input = usage.input + usage.cache_read + usage.cache_write;
                let context_tokens = input + usage.output;
                let mut status = format!(
                    "turn 1 · ctx {} · in {} (cache {}) · out {}",
                    compact(context_tokens),
                    compact(input),
                    compact(usage.cache_read),
                    compact(usage.output)
                );
                if let Some(cost) = turn.cost {
                    status.push_str(&format!(" · ${cost:.4}"));
                }
                on(AgentEvent::TurnEnd {
                    turn: 1,
                    usage,
                    cumulative: usage,
                    context_tokens,
                    status,
                });
                return Ok(());
            }
        };
        self.tool_ctx.cwd = self.cwd.clone();
        self.tool_ctx.cancel = self.cancel.clone();
        let mut cumulative = Usage::default();
        let mut continuations = 0;
        for turn in 1..=self.max_turns {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let req = Request {
                system: self.system.clone(),
                session_id: self.session_id.clone(),
                messages: for_model(&self.messages, &self.model),
                tools: self.tools.iter().map(|t| t.spec()).collect(),
                max_tokens: self.max_tokens,
                reasoning: self.reasoning.clone(),
            };
            let result = with_retry(&self.cancel, || {
                provider.stream(
                    &req,
                    &mut |event| on(AgentEvent::Provider(event.clone())),
                    &self.cancel,
                )
            });
            let assistant = match result {
                Ok(m) => m,
                Err(_) if self.cancel.load(Ordering::Relaxed) => return Ok(()),
                Err(e) => {
                    on(AgentEvent::Error(e.to_string()));
                    return Err(e);
                }
            };
            let usage = assistant.usage.unwrap_or_default();
            cumulative += usage;
            let input = usage.input + usage.cache_read + usage.cache_write;
            let context_tokens = input + usage.output;
            let mut status = format!(
                "turn {turn} · ctx {} · in {} (cache {}) · out {}",
                compact(context_tokens),
                compact(input),
                compact(usage.cache_read),
                compact(usage.output)
            );
            if self.model.provider == "chatgpt" {
                status.push_str(" · plan");
            }
            let stop = assistant.stop_reason;
            let calls: Vec<_> = assistant
                .content
                .iter()
                .filter_map(|b| match b {
                    Block::ToolCall {
                        id,
                        name,
                        arguments,
                    } => Some((id.clone(), name.clone(), arguments.clone())),
                    _ => None,
                })
                .collect();
            self.messages.push(assistant);
            on(AgentEvent::TurnEnd {
                turn,
                usage,
                cumulative,
                context_tokens,
                status,
            });
            if self.cancel.load(Ordering::Relaxed) || stop == Some(StopReason::Aborted) {
                if !calls.is_empty() {
                    self.messages.push(Message::new(
                        Role::User,
                        calls
                            .into_iter()
                            .map(|(id, _, _)| cancelled_tool_result(id))
                            .collect(),
                    ));
                }
                return Ok(());
            }
            if stop == Some(StopReason::Error) {
                let e = ProviderError::new("provider stopped with an error");
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            if calls.is_empty() {
                if stop == Some(StopReason::Length) && continuations < 2 {
                    continuations += 1;
                    self.messages.push(Message::text(
                        Role::User,
                        "[harn] Your response was cut off by the output limit; continue.",
                    ));
                    continue;
                }
                return Ok(());
            }
            let mut results = Vec::new();
            for (id, name, args) in calls {
                if self.cancel.load(Ordering::Relaxed) {
                    results.push(cancelled_tool_result(id));
                    continue;
                }
                on(AgentEvent::ToolStart {
                    id: id.clone(),
                    name: name.clone(),
                    args: args.clone(),
                });
                let output = if !args.is_object() {
                    ToolOutput::error("invalid JSON tool arguments (expected an object)")
                } else if let Some(tool) = self.tools.iter().find(|t| t.spec().name == name) {
                    tool.run(&args, &self.tool_ctx)
                } else {
                    ToolOutput::error(format!("unknown tool: {name}"))
                };
                on(AgentEvent::ToolEnd {
                    id: id.clone(),
                    output: output.content.clone(),
                    is_error: output.is_error,
                });
                results.push(Block::ToolResult {
                    call_id: id,
                    content: output.content,
                    is_error: output.is_error,
                });
            }
            self.messages.push(Message::new(Role::User, results));
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
        }
        let e = ProviderError::new(format!("maximum turns ({}) reached", self.max_turns));
        on(AgentEvent::Error(e.to_string()));
        Err(e)
    }
}

#[cfg(test)]
mod tests;
