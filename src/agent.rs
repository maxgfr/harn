use crate::{
    backend::Backend,
    context,
    message::{Block, Message, Role, StopReason, Usage, for_model, pending_tool_results},
    provider::{Event, ModelRef, Provider, ProviderError, Request, with_retry},
    session::{Session, summary_message},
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
    Retry(String),
}

pub struct Agent {
    pub backend: Backend,
    pub session_id: String,
    pub session: Option<Session>,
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
    pending_results: Option<Message>,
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

/// Stream attempts are independent; only publish a Done event for the accepted attempt.
fn stream_with_retry(
    provider: &dyn Provider,
    request: &Request,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<Message, ProviderError> {
    let mut partial = false;
    let message = with_retry(cancel, || {
        if partial {
            on(AgentEvent::Retry("[harn] retrying…".into()));
        }
        partial = false;
        provider.stream(
            request,
            &mut |event| {
                if !matches!(event, Event::Done(_)) {
                    partial = true;
                    on(AgentEvent::Provider(event.clone()));
                }
            },
            cancel,
        )
    })?;
    on(AgentEvent::Provider(Event::Done(message.clone())));
    Ok(message)
}

fn storage_error(e: std::io::Error) -> ProviderError {
    ProviderError::new(format!("could not persist session: {e}"))
}

fn push(
    messages: &mut Vec<Message>,
    session: &Option<Session>,
    message: Message,
) -> Result<(), ProviderError> {
    if let Some(session) = session {
        session.append_message(&message).map_err(storage_error)?;
    }
    messages.push(message);
    Ok(())
}

// Preserve the completed results in memory even when disk persistence fails,
// and retry the record before accepting another prompt.
fn store_results(
    messages: &mut Vec<Message>,
    session: &Option<Session>,
    pending_results: &mut Option<Message>,
    results: Vec<Block>,
) -> Result<(), ProviderError> {
    let message = Message::new(Role::User, results);
    messages.push(message.clone());
    if let Some(session) = session
        && let Err(e) = session.append_message(&message)
    {
        *pending_results = Some(message);
        return Err(storage_error(e));
    }
    Ok(())
}

impl Agent {
    pub fn attach_session(&mut self, session: Session) -> Result<(), ProviderError> {
        let (_, messages, model, claude_id) = session.load().map_err(storage_error)?;
        self.session_id = session.header.id.clone();
        self.messages = messages;
        if self.model != model {
            session
                .append_model_change(&self.model)
                .map_err(storage_error)?;
        } else if let Backend::ClaudeCode(backend) = &mut self.backend {
            backend.session_id = claude_id;
        }
        self.session = Some(session);
        self.pending_results = None;
        Ok(())
    }

    pub fn switch_model(
        &mut self,
        model: ModelRef,
        mut backend: Backend,
    ) -> Result<(), ProviderError> {
        self.flush_pending_results()?;
        if self.model != model {
            if let Some(session) = &self.session {
                session.append_model_change(&model).map_err(storage_error)?;
            }
        } else if let (Backend::ClaudeCode(old), Backend::ClaudeCode(new)) =
            (&self.backend, &mut backend)
        {
            new.session_id = old.session_id.clone();
        }
        self.model = model;
        self.backend = backend;
        Ok(())
    }

    /// Summarize the transcript without tools; only replace history after a successful result.
    pub fn compact(
        &mut self,
        focus: &str,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.flush_pending_results()?;
        if self.messages.is_empty() {
            return Ok(());
        }
        let instruction = format!(
            "Summarize the earlier conversation into a concise handoff note. Include goals, decisions, progress, files, and remaining work. Do not perform tasks or use tools. Focus: {focus}"
        );
        // Render history as data, not protocol tool calls (which some providers
        // reject when the request intentionally has no tool definitions).
        let mut history = self.messages.clone();
        for message in &mut history {
            message
                .content
                .retain(|block| !matches!(block, Block::Thinking { .. }));
        }
        let history = serde_json::to_string(&history)
            .map_err(|_| ProviderError::new("could not encode conversation"))?;
        let text = format!("{instruction}\n\nConversation:\n{history}");
        let message = match &self.backend {
            Backend::Native(provider) => {
                let request = Request {
                    system: "You are summarizing a conversation, not executing it.".into(),
                    session_id: self.session_id.clone(),
                    messages: vec![Message::text(Role::User, text)],
                    tools: vec![],
                    max_tokens: self.max_tokens,
                    reasoning: self.reasoning.clone(),
                };
                stream_with_retry(provider.as_ref(), &request, &self.cancel, on)?
            }
            Backend::ClaudeCode(backend) => {
                backend
                    .summarize(&self.model, &self.cwd, &text, &self.cancel, on)?
                    .message
            }
        };
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        if matches!(
            message.stop_reason,
            Some(
                StopReason::Error | StopReason::Aborted | StopReason::Length | StopReason::ToolUse
            )
        ) || message
            .content
            .iter()
            .any(|b| matches!(b, Block::ToolCall { .. }))
        {
            return Err(ProviderError::new(
                "compaction did not return a complete summary",
            ));
        }
        let summary: String = message
            .content
            .iter()
            .filter_map(|b| match b {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if summary.trim().is_empty() {
            return Err(ProviderError::new("empty compaction summary"));
        }
        if let Some(session) = &self.session {
            session
                .append_compaction(&summary, self.messages.len())
                .map_err(storage_error)?;
        }
        self.messages = vec![summary_message(&summary)];
        if let Backend::ClaudeCode(backend) = &mut self.backend {
            backend.session_id = None;
        }
        Ok(())
    }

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
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            backend,
            session_id,
            session: None,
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
            pending_results: None,
        }
    }

    fn flush_pending_results(&mut self) -> Result<(), ProviderError> {
        if let Some(message) = &self.pending_results {
            if let Some(session) = &self.session {
                session.append_message(message).map_err(storage_error)?;
            }
            self.pending_results = None;
        }
        let pending = pending_tool_results(&self.messages);
        if !pending.is_empty() {
            store_results(
                &mut self.messages,
                &self.session,
                &mut self.pending_results,
                pending,
            )?;
        }
        Ok(())
    }

    pub fn prompt(
        &mut self,
        text: impl Into<String>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.flush_pending_results()?;
        let text = text.into();
        push(
            &mut self.messages,
            &self.session,
            Message::text(Role::User, &text),
        )?;
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let provider = match &mut self.backend {
            Backend::Native(provider) => provider,
            Backend::ClaudeCode(backend) => {
                let previous = backend.session_id.clone();
                let prompt = if previous.is_none() && self.messages.len() > 1 {
                    format!(
                        "Previous conversation (for context):\n{}\n\nCurrent user request:\n{text}",
                        serde_json::to_string(&for_model(
                            &self.messages[..self.messages.len() - 1],
                            &self.model
                        ))
                        .map_err(|_| ProviderError::new("could not encode handoff"))?
                    )
                } else {
                    text
                };
                let result = backend.prompt(&self.model, &self.cwd, &prompt, &self.cancel, on);
                if backend.session_id != previous
                    && let (Some(session), Some(id)) = (&self.session, &backend.session_id)
                {
                    session.append_claude_session(id).map_err(storage_error)?;
                }
                let turn = match result {
                    Ok(turn) => turn,
                    Err(e) => {
                        on(AgentEvent::Error(e.to_string()));
                        return Err(e);
                    }
                };
                let usage = turn.message.usage.unwrap_or_default();
                push(&mut self.messages, &self.session, turn.message)?;
                let input = usage
                    .input
                    .saturating_add(usage.cache_read)
                    .saturating_add(usage.cache_write);
                let context_tokens = input.saturating_add(usage.output);
                let mut status = format!(
                    "turn 1 · ctx {} · in {} (cache {}) · out {}",
                    compact(context_tokens),
                    compact(input),
                    compact(usage.cache_read),
                    compact(usage.output)
                );
                if let Some(cost) = turn.cost {
                    status.push_str(&format!(" · ≈${cost:.2} api-equiv"));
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
            let result = stream_with_retry(provider.as_ref(), &req, &self.cancel, on);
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
            let input = usage
                .input
                .saturating_add(usage.cache_read)
                .saturating_add(usage.cache_write);
            let context_tokens = input.saturating_add(usage.output);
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
            let mut ids = std::collections::HashSet::new();
            if calls
                .iter()
                .any(|(id, name, _)| id.is_empty() || name.is_empty() || !ids.insert(id))
            {
                let e = ProviderError::new("provider returned an invalid tool call");
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            push(&mut self.messages, &self.session, assistant)?;
            on(AgentEvent::TurnEnd {
                turn,
                usage,
                cumulative,
                context_tokens,
                status,
            });
            let cancelled =
                self.cancel.load(Ordering::Relaxed) || stop == Some(StopReason::Aborted);
            let failed = stop == Some(StopReason::Error);
            let incomplete = stop == Some(StopReason::Length) && !calls.is_empty();
            if cancelled || failed || incomplete {
                if !calls.is_empty() {
                    store_results(
                        &mut self.messages,
                        &self.session,
                        &mut self.pending_results,
                        calls
                            .into_iter()
                            .map(|(id, _, _)| cancelled_tool_result(id))
                            .collect(),
                    )?;
                }
                if cancelled {
                    return Ok(());
                }
                let e = ProviderError::new(if failed {
                    "provider stopped with an error"
                } else {
                    "output limit reached during tool calls"
                });
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            if calls.is_empty() {
                if stop == Some(StopReason::Length) && continuations < 2 {
                    continuations += 1;
                    push(
                        &mut self.messages,
                        &self.session,
                        Message::text(
                            Role::User,
                            "[harn] Your response was cut off by the output limit; continue.",
                        ),
                    )?;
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
                let output = if self.cancel.load(Ordering::Relaxed) {
                    ToolOutput::error("cancelled")
                } else if !args.is_object() {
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
            store_results(
                &mut self.messages,
                &self.session,
                &mut self.pending_results,
                results,
            )?;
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
