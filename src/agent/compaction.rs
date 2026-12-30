use super::*;

impl Agent {
    /// Summarize the transcript without tools; only replace history after a successful result.
    pub fn compact(
        &mut self,
        focus: &str,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.begin_meter()?;
        self.sync_context().map_err(storage_error)?;
        self.compact_inner(focus, false, on)
    }

    pub(super) fn compact_inner(
        &mut self,
        focus: &str,
        fallback: bool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        if self.messages.is_empty() {
            return Ok(());
        }
        let focus = if matches!(self.backend, Backend::Native(_)) {
            self.begin_native(on)?;
            self.precompact(focus, fallback, on)?
        } else {
            focus.into()
        };
        let mut instruction = format!(
            "Summarize the earlier conversation into a concise handoff note. Include goals, decisions, progress, files, and remaining work. Do not perform tasks or use tools. Focus: {focus}"
        );
        // The shortened conversation can miss the request in progress.
        if fallback && let Some(request) = self.current_request() {
            instruction.push_str(&format!(
                "\n\nThe user's current request, not finished yet:\n{request}"
            ));
        }
        // Render history as data, not protocol tool calls (which some providers
        // reject when the request intentionally has no tool definitions).
        let mut history = self.messages.clone();
        for message in &mut history {
            if let Some(replay) = &mut message.replay {
                replay.raw_arguments.clear();
            }
            message
                .content
                .retain(|block| !matches!(block, Block::Thinking { .. }));
        }
        crate::message::strip_images(&mut history);
        let mut history = serde_json::to_string(&history)
            .map_err(|_| ProviderError::new("could not encode conversation"))?;
        // Leave room for the summary itself. When the server alone knows the
        // limit, bound the summary by the size of the rejected input. Keep both the task and recent work.
        let mut max_tokens = self.max_tokens;
        let window = self.meter.prices.window(&self.model);
        let shorten = |history: &mut String, max_tokens: &mut u32| {
            let limit = window.unwrap_or(history.len() as u64 / 8 + 256).max(1);
            *max_tokens = (*max_tokens).min((limit / 4).clamp(1, u32::MAX as u64) as u32);
            let half = limit.saturating_sub(u64::from(*max_tokens) + 128).max(1);
            keep_ends(history, half as usize);
        };
        if fallback {
            shorten(&mut history, &mut max_tokens);
        }
        let text = |history: &str| format!("{instruction}\n\nConversation:\n{history}");
        let mut status_only = |event| {
            if matches!(event, AgentEvent::Retry(_) | AgentEvent::Error(_)) {
                on(event);
            }
        };
        let budget = self.meter.budget_left();
        let (message, reported) = match &mut self.backend {
            Backend::Native(provider) => {
                let mut request = Request {
                    system: "You are summarizing a conversation, not executing it.".into(),
                    session_id: self.session_id.clone(),
                    messages: vec![Message::text(Role::User, text(&history))],
                    tools: vec![],
                    max_tokens,
                    reasoning: self.reasoning.clone(),
                };
                let provider = provider.as_ref();
                let mut charge =
                    meter::charge(&mut self.meter, &self.session, &self.model, provider);
                let mut send = |request: &Request| {
                    stream_with_retry(
                        provider,
                        request,
                        &self.cancel,
                        &mut status_only,
                        &mut charge,
                    )
                };
                let message = match send(&request) {
                    // The whole conversation no longer fits, not even to be summarized.
                    Err(e) if !fallback && e.is_context_overflow() => {
                        shorten(&mut history, &mut max_tokens);
                        request.messages = vec![Message::text(Role::User, text(&history))];
                        request.max_tokens = max_tokens;
                        send(&request)
                    }
                    result => result,
                };
                let mut message = match message {
                    // The cancellation closed the connection before any answer.
                    Err(_) if self.cancel.load(Ordering::Relaxed) => return Ok(()),
                    message => message?,
                };
                if message.stop_reason == Some(StopReason::Aborted) {
                    // Like a cancelled turn: an estimate, or the session cost is lost.
                    let sent = || freehand::history_tokens(&request.messages, &self.model);
                    let written =
                        freehand::history_tokens(std::slice::from_ref(&message), &self.model);
                    let known = message.usage.unwrap_or_else(|| Usage {
                        input: sent(),
                        ..Default::default()
                    });
                    message.usage = Some(Usage {
                        output: known.output.max(written),
                        ..known
                    });
                }
                (message, None)
            }
            Backend::ClaudeCode(backend) => {
                backend.effort = self.reasoning.clone();
                backend.budget_usd = budget;
                let result = backend.summarize(
                    &self.model,
                    &self.cwd,
                    &text(&history),
                    &self.cancel,
                    &mut status_only,
                );
                match (result, backend.failed.take()) {
                    (Ok(turn), _) => (turn.message, turn.cost),
                    (Err(e), failed) => {
                        // A failed summary was paid for too.
                        if let Some(turn) = failed {
                            self.record_summary_usage(&turn.message, turn.cost)?;
                        }
                        return Err(e);
                    }
                }
            }
        };
        self.record_summary_usage(&message, reported)?;
        let usage = message.usage.unwrap_or_default();
        self.end_turn(1, usage, None, "compaction".into(), on)?;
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
        let carried = fallback.then(|| self.carry_over());
        if let Some(session) = &self.session {
            session
                .append_compaction(&summary, self.messages.len())
                .map_err(storage_error)?;
        }
        let messages = self.messages.len();
        self.messages = vec![summary_message(&summary)];
        self.context_history = Default::default();
        if let Some(f) = &mut self.freehand {
            f.estimate = None;
            f.status = Some(usage.total_input().saturating_add(usage.output));
            self.sync_context().map_err(storage_error)?;
        }
        // Before anything can stop the work: a hook, or the end of harn.
        if let Some(note) = carried {
            if let Some(session) = &self.session {
                session.append_message(&note).map_err(storage_error)?;
            }
            self.messages.push(note);
        }
        if let Backend::ClaudeCode(backend) = &mut self.backend {
            backend.session_id = None;
            self.meter.claude_total = 0.0;
        }
        let tokens = message
            .usage
            .map(|u| u.output)
            .filter(|n| *n > 0)
            .unwrap_or_else(|| summary.len().div_ceil(4) as u64);
        on(AgentEvent::Compacted { messages, tokens });
        if matches!(self.backend, Backend::Native(_)) {
            self.hook_started = false;
            self.hook_source = "compact".into();
            self.start_hooks(on)?;
        }
        Ok(())
    }
}

/// Keep the first and last `half` bytes. Bytes follow tokens more closely than
/// characters do: a Chinese character takes three bytes and about one token.
pub(super) fn keep_ends(text: &mut String, half: usize) {
    if text.len() <= half.saturating_mul(2) {
        return;
    }
    let (mut head, mut tail) = (half, text.len() - half);
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    text.replace_range(head..tail, "\n…[truncated]…\n");
}
