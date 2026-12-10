use super::*;

impl Agent {
    /// Summarize the transcript without tools; only replace history after a successful result.
    pub fn compact(
        &mut self,
        focus: &str,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.begin_meter()?;
        if self.messages.is_empty() {
            return Ok(());
        }
        let focus = if matches!(self.backend, Backend::Native(_)) {
            self.begin_native(on)?;
            self.precompact(focus, on)?
        } else {
            focus.into()
        };
        let instruction = format!(
            "Summarize the earlier conversation into a concise handoff note. Include goals, decisions, progress, files, and remaining work. Do not perform tasks or use tools. Focus: {focus}"
        );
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
        let history = serde_json::to_string(&history)
            .map_err(|_| ProviderError::new("could not encode conversation"))?;
        let text = format!("{instruction}\n\nConversation:\n{history}");
        let mut status_only = |event| {
            if matches!(event, AgentEvent::Retry(_) | AgentEvent::Error(_)) {
                on(event);
            }
        };
        let (message, reported) = match &self.backend {
            Backend::Native(provider) => {
                let request = Request {
                    system: "You are summarizing a conversation, not executing it.".into(),
                    session_id: self.session_id.clone(),
                    messages: vec![Message::text(Role::User, text)],
                    tools: vec![],
                    max_tokens: self.max_tokens,
                    reasoning: self.reasoning.clone(),
                };
                (
                    stream_with_retry(provider.as_ref(), &request, &self.cancel, &mut status_only)?,
                    None,
                )
            }
            Backend::ClaudeCode(backend) => {
                let turn = backend.summarize(
                    &self.model,
                    &self.cwd,
                    &text,
                    &self.cancel,
                    &mut status_only,
                )?;
                (turn.message, turn.cost)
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
        if let Some(session) = &self.session {
            session
                .append_compaction(&summary, self.messages.len())
                .map_err(storage_error)?;
        }
        let messages = self.messages.len();
        self.messages = vec![summary_message(&summary)];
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
