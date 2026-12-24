use super::*;
use crate::hooks::{Event as HookEvent, HookSession, Outcome, ToolEvent, projection::Call};
use crate::permissions::Decision;
use serde_json::{Value, json};
use std::time::Instant;

impl Agent {
    pub(super) fn hook(
        &self,
        event: HookEvent,
        fields: Value,
        call: Option<ToolEvent>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Outcome, ProviderError> {
        if !matches!(self.backend, Backend::Native(_)) || !self.hooks.has(event) {
            return Ok(Outcome::default());
        }
        let session = HookSession {
            id: self.session_id.clone(),
            transcript: self.session.as_ref().map(|s| s.path.clone()),
            model: self.model.to_string(),
            turn: self.hook_turn.clone(),
            interactive: self.hook_interactive || self.approval.is_some(),
        };
        self.hooks
            .dispatch(&session, event, fields, call, &self.tool_ctx, on)
    }

    pub(super) fn begin_native(
        &mut self,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.tool_ctx.cancel = self.cancel.clone();
        self.tool_ctx.cwd = self.cwd.clone();
        self.hooks
            .validate()
            .and_then(|_| self.hooks.check_trust())
            .map_err(|e| ProviderError::new(e.to_string()))?;
        self.hook_turn = crate::session::run_id();
        self.start_hooks(on)
    }
    pub(super) fn start_hooks(
        &mut self,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        if !self.hook_started {
            let vote = self.hook(
                HookEvent::SessionStart,
                json!({"source":self.hook_source,"model":self.model.to_string()}),
                None,
                on,
            )?;
            vote.require_accept()?;
            // Only an accepted start counts; a halted start runs again next prompt.
            self.hook_started = true;
            self.start_context = vote.context;
        }
        Ok(())
    }

    /// End the active native lifecycle before orderly shutdown or a session swap.
    pub fn end_hooks(&mut self, reason: &str, on: &mut dyn FnMut(AgentEvent)) {
        if self.hook_started {
            if let Err(e) = self.hook(HookEvent::SessionEnd, json!({"reason":reason}), None, on) {
                on(AgentEvent::HookMessage(e.to_string()));
            }
            self.hook_started = false;
            self.start_context.clear();
        }
    }

    /// Emit after an interactive client presents a native tool permission prompt.
    pub fn permission_notification(
        &self,
        message: &str,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.hook(
            HookEvent::Notification,
            json!({"notification_type":"permission_prompt","title":"harn","message":message}),
            None,
            on,
        )?;
        Ok(())
    }

    pub(super) fn screen_prompt(
        &mut self,
        typed: String,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<String, ProviderError> {
        self.begin_native(on)?;
        let expanded = self
            .hooks
            .customization
            .expand(&typed)
            .map_err(ProviderError::new)?
            .or_else(|| crate::context::expand_skill(&self.cwd, &typed));
        let vote = self.hook(
            HookEvent::UserPromptSubmit,
            json!({"prompt":expanded.as_ref().unwrap_or(&typed)}),
            None,
            on,
        )?;
        vote.require_accept()?;
        let rewrite = vote.rewrite.as_ref().and_then(Value::as_str);
        self.record_prompt(rewrite.unwrap_or(&typed))?;
        let mut text = rewrite.map(str::to_owned).or(expanded).unwrap_or(typed);
        if !self.start_context.is_empty() {
            text.push_str(&std::mem::take(&mut self.start_context));
        }
        vote.attach(&mut text);
        Ok(text)
    }

    pub(super) fn precompact(
        &self,
        focus: &str,
        fallback: bool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<String, ProviderError> {
        let vote = self.hook(
            HookEvent::PreCompact,
            json!({"trigger":if fallback {"auto"} else {"manual"},"custom_instructions":(!focus.is_empty()).then_some(focus)}),
            None,
            on,
        )?;
        vote.require_accept()?;
        let mut focus = focus.to_owned();
        vote.attach(&mut focus);
        Ok(focus)
    }

    pub(super) fn stop_hook(
        &self,
        active: bool,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Option<String>, ProviderError> {
        if !self.hooks.has(HookEvent::Stop) {
            return Ok(None);
        }
        let last = self
            .messages
            .last()
            .into_iter()
            .flat_map(|m| &m.content)
            .filter_map(|b| {
                if let Block::Text { text } = b {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect::<String>();
        let vote = self.hook(
            HookEvent::Stop,
            json!({"stop_hook_active":active,"last_assistant_message":last}),
            None,
            on,
        )?;
        if vote.halt.is_some() || vote.block.is_none() && vote.context.is_empty() {
            return Ok(None);
        }
        if active {
            on(AgentEvent::HookMessage(
                "Stop hook continuation limit reached".into(),
            ));
            return Ok(None);
        }
        let mut msg = vote.block.clone().unwrap_or_default();
        vote.attach(&mut msg);
        Ok(Some(msg))
    }

    pub(super) fn hooked_call(
        &mut self,
        call: &(String, String, Value),
        index: Option<usize>,
        halt: &mut Option<ProviderError>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<ToolOutput, ProviderError> {
        let (id, name, args) = call;
        on(AgentEvent::ToolStart {
            id: id.clone(),
            name: name.clone(),
            args: args.clone(),
        });
        let Some(index) = index else {
            return Ok(ToolOutput::error(format!("unknown tool: {name}")));
        };
        if self.cancel.load(Ordering::Acquire) {
            return Ok(ToolOutput::error("cancelled"));
        }
        let original = match Call::new(name, args, &self.tool_ctx) {
            Ok(c) => c,
            Err(e) => return Ok(ToolOutput::error(e)),
        };
        let checked = match self.hooks.rules.check(&original, &self.tool_ctx) {
            Ok(c) => c,
            Err(e) => return Ok(ToolOutput::error(e)),
        };
        if checked.decision == Decision::Deny {
            return Ok(ToolOutput::error("denied by permission rule"));
        }
        let pre = self.hook(
            HookEvent::PreToolUse,
            json!({}),
            Some(ToolEvent {
                id,
                call: &original,
                result: None,
            }),
            on,
        )?;
        if let Some(reason) = pre.halt {
            return Err(ProviderError::new(reason));
        }
        if let Some(reason) = pre.block {
            return Ok(ToolOutput::error(reason));
        }
        let effective = pre.rewrite.as_ref().unwrap_or(args);
        let updated = pre
            .rewrite
            .as_ref()
            .map(|args| Call::new(name, args, &self.tool_ctx))
            .transpose()
            .map_err(ProviderError::new)?;
        let projected = updated.as_ref().unwrap_or(&original);
        let mut final_check = match self.hooks.rules.check(projected, &self.tool_ctx) {
            Ok(c) => c,
            Err(e) => return Ok(ToolOutput::error(e)),
        };
        let asked = if self.ask_all {
            Decision::Ask
        } else {
            Decision::Allow
        };
        let decision = checked.decision.max(final_check.decision).max(asked);
        if decision == Decision::Deny {
            return Ok(ToolOutput::error("denied by permission rule"));
        }
        let preapproved = checked.bash_preapproved && final_check.bash_preapproved;
        if decision == Decision::Ask || (pre.ask.is_some() && !preapproved) {
            let key = if name == "bash" { "command" } else { "path" };
            let original_summary = preview_line(args[key].as_str().unwrap_or(name));
            let same_target = effective[key] == args[key]
                || key == "path"
                    && args[key]
                        .as_str()
                        .zip(effective[key].as_str())
                        .is_some_and(|(a, b)| self.tool_ctx.resolve(a) == self.tool_ctx.resolve(b));
            let request = ApprovalRequest {
                id: id.clone(),
                name: name.clone(),
                summary: if same_target {
                    original_summary
                } else {
                    format!("[rewritten by hook] original: {original_summary}")
                },
                reason: preview_line(pre.ask.as_deref().unwrap_or(
                    if checked.decision.max(final_check.decision) == Decision::Ask {
                        "permission rule"
                    } else {
                        "ask mode"
                    },
                )),
            };
            if self.approval.is_none() {
                on(AgentEvent::PermissionRequired {
                    id: request.id,
                    name: request.name,
                    summary: request.summary,
                    reason: request.reason,
                });
                *halt = Some(ProviderError::new("approval required"));
                return Ok(ToolOutput::error("approval required"));
            }
            if matches!(name.as_str(), "read" | "edit" | "write") && final_check.target.is_none() {
                let target = self
                    .tool_ctx
                    .resolve(effective["path"].as_str().unwrap())
                    .ok()
                    .and_then(|path| crate::permissions::target(&path).ok());
                if target.is_none() {
                    return Ok(ToolOutput::error("cannot resolve approval target"));
                }
                final_check.target = target;
            }
            self.permission_notification(&format!("Approval requested for {name}"), on)?;
            if self.cancel.load(Ordering::Acquire) || !self.approval.as_mut().unwrap()(&request) {
                return Ok(ToolOutput::error("approval declined"));
            }
        }
        let screen = self.hooks.screens(projected);
        self.hooks
            .check_trust()
            .map_err(|e| ProviderError::new(e.to_string()))?;
        if self.cancel.load(Ordering::Acquire) {
            return Ok(ToolOutput::error("cancelled"));
        }
        if let Some(s) = &self.session {
            s.tool_started(id).map_err(storage_error)?;
        }
        self.tool_ctx.permission_target = final_check.target;
        self.tool_ctx.screen_output = screen;
        let start = Instant::now();
        let mut output = self.tools[index].run(effective, &self.tool_ctx);
        self.tool_ctx.permission_target = None;
        self.tool_ctx.screen_output = false;
        if screen {
            if self.cancel.load(Ordering::Acquire) {
                return Ok(ToolOutput::error("cancelled"));
            }
            let call = ToolEvent {
                id,
                call: projected,
                result: Some((&output, start.elapsed().as_millis() as u64)),
            };
            let post = self.hook(HookEvent::PostToolUse, json!({}), Some(call), on)?;
            if let Some(reason) = &post.halt {
                *halt = Some(ProviderError::new(reason.clone()));
                post.screen(&mut output);
                return Ok(output);
            }
            if self.cancel.load(Ordering::Acquire) {
                return Ok(ToolOutput::error("cancelled"));
            }
            post.screen(&mut output);
        }
        pre.attach(&mut output.content);
        Ok(output)
    }
}

fn preview_line(text: &str) -> String {
    let clean = crate::terminal::Filter::default().push(text);
    let mut chars = clean.chars();
    let mut out: String = chars
        .by_ref()
        .take(240)
        .map(|c| match c {
            '\n'
            | '\t'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => ' ',
            other => other,
        })
        .collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
