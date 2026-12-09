use super::{
    CONTEXT_LIMIT, Dialect, Event, Handler, Hooks, LIMIT,
    projection::{Call, fields},
    runner::{self, Environment, Failure, Output},
};
use crate::{
    agent::AgentEvent,
    provider::ProviderError,
    tools::{ToolCtx, ToolOutput},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) struct HookSession {
    pub id: String,
    pub transcript: Option<PathBuf>,
    pub model: String,
    pub turn: String,
    pub interactive: bool,
}
pub(crate) struct ToolEvent<'a> {
    pub id: &'a str,
    pub call: &'a Call,
    pub result: Option<(&'a ToolOutput, u64)>,
}

#[derive(Default)]
pub(crate) struct Outcome {
    pub halt: Option<String>,
    pub block: Option<String>,
    pub ask: Option<String>,
    pub rewrite: Option<Value>,
    pub context: String,
    message: Option<String>,
}
const WITHHELD: &str = "[harn] tool result withheld by hook";
fn bounded(s: &str, limit: usize) -> String {
    if limit < 3 && s.len() > limit {
        return String::new();
    }
    if s.len() <= limit {
        return s.into();
    }
    let mut end = limit.saturating_sub(3);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}
fn append(s: &mut String, addition: &str) {
    if !addition.is_empty() && s.len() + 20 < CONTEXT_LIMIT {
        s.push_str("\n[harn hook] ");
        s.push_str(&bounded(addition, CONTEXT_LIMIT - s.len()));
    }
}
impl Outcome {
    pub fn attach(&self, text: &mut String) {
        text.push_str(&self.context);
    }
    fn combine(&mut self, mut other: Self) {
        if let Some(reason) = other.halt.take() {
            self.halt.get_or_insert(reason);
        }
        if let Some(reason) = other.block.take() {
            self.block.get_or_insert(reason);
        }
        self.ask = self.ask.take().or(other.ask);
        if let Some(v) = other.rewrite {
            if self.rewrite.as_ref().is_some_and(|old| *old != v) {
                self.block = Some("[harn] conflicting hook replacements".into());
            } else {
                self.rewrite = Some(v);
            }
        }
        let remaining = CONTEXT_LIMIT.saturating_sub(self.context.len());
        if remaining > 3 {
            self.context.push_str(&bounded(&other.context, remaining));
        }
    }
    pub fn require_accept(&self) -> Result<(), ProviderError> {
        if let Some(reason) = self.halt.as_ref().or(self.block.as_ref()) {
            Err(ProviderError::new(
                crate::terminal::Filter::default().push(reason),
            ))
        } else {
            Ok(())
        }
    }
    pub fn screen(&self, out: &mut ToolOutput) {
        if self.halt.is_some() || self.block.is_some() {
            out.content = WITHHELD.into();
            return;
        }
        if let Some(s) = self.rewrite.as_ref().and_then(Value::as_str) {
            out.content = s.into();
        }
        self.attach(&mut out.content);
    }
}

fn blocking(event: Event, d: Dialect, reason: &str) -> Outcome {
    let mut result = Outcome::default();
    let reason = bounded(
        if reason.trim().is_empty() {
            "blocked by hook"
        } else {
            reason
        },
        CONTEXT_LIMIT,
    );
    match event {
        Event::PostToolUse if d == Dialect::Codex => result.rewrite = Some(reason.into()),
        Event::PostToolUse => append(&mut result.context, &reason),
        Event::UserPromptSubmit | Event::PreToolUse | Event::Stop | Event::PreCompact => {
            result.block = Some(reason)
        }
        _ => result.message = Some(reason),
    }
    result
}

enum Invalid {
    Response,
    Rewrite,
}
fn decision(
    h: &Handler,
    output: Output,
    tool: Option<&ToolEvent<'_>>,
    ctx: &ToolCtx,
) -> Result<Outcome, Invalid> {
    use Event::*;
    let e = h.event;
    let d = h.dialect;
    if output.code == Some(2) && !(e == PreCompact && d == Dialect::Codex) {
        return Ok(blocking(e, d, output.stderr.trim()));
    }
    if output.code != Some(0) {
        return Err(Invalid::Response);
    }
    let text = output.stdout.trim();
    let mut vote = Outcome::default();
    if !text.starts_with('{') {
        if matches!(e, SessionStart | UserPromptSubmit) || (e == PreCompact && d != Dialect::Codex)
        {
            append(&mut vote.context, text);
        }
        return Ok(vote);
    }
    let attempted_output =
        text.contains("\"updatedToolOutput\"") || text.contains("\"updatedMCPToolOutput\"");
    let obj: Value = serde_json::from_str(text).map_err(|_| {
        if attempted_output {
            Invalid::Rewrite
        } else {
            Invalid::Response
        }
    })?;
    let specific = obj.get("hookSpecificOutput");
    let rewrite = attempted_output
        || specific.is_some_and(|s| {
            [
                "updatedInput",
                "updatedPrompt",
                "updatedToolOutput",
                "updatedMCPToolOutput",
            ]
            .iter()
            .any(|k| s.get(k).is_some())
        });
    let invalid = || {
        if rewrite {
            Invalid::Rewrite
        } else {
            Invalid::Response
        }
    };
    if !fields(
        &obj,
        &[
            "decision",
            "reason",
            "continue",
            "stopReason",
            "systemMessage",
            "suppressOutput",
            "hookSpecificOutput",
        ],
    ) {
        return Err(invalid());
    }
    for k in ["decision", "reason", "stopReason", "systemMessage"] {
        if obj.get(k).is_some_and(|v| !v.is_string()) {
            return Err(invalid());
        }
    }
    for k in ["continue", "suppressOutput"] {
        if obj.get(k).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid());
        }
    }
    if d == Dialect::Codex && matches!(e, PreToolUse | PostToolUse) && obj["suppressOutput"] == true
    {
        return Err(invalid());
    }
    let reason = obj["reason"].as_str().unwrap_or("blocked by hook");
    if let Some(decision) = obj["decision"].as_str() {
        match decision {
            "block"
                if matches!(e, UserPromptSubmit | Stop | PreToolUse | PostToolUse)
                    || (e == PreCompact && d != Dialect::Codex) =>
            {
                if d == Dialect::Codex
                    && matches!(e, PreToolUse | PostToolUse)
                    && obj["reason"].as_str().is_none_or(|s| s.trim().is_empty())
                {
                    return Err(invalid());
                }
                vote = blocking(e, d, reason);
            }
            "approve" if e == PreToolUse && d != Dialect::Codex => {}
            _ => return Err(invalid()),
        }
    }
    if obj["continue"] == false {
        let reason = bounded(
            obj["stopReason"].as_str().unwrap_or("stopped by hook"),
            CONTEXT_LIMIT,
        );
        match (d, e) {
            (Dialect::Codex, PreToolUse) => return Err(invalid()),
            (Dialect::Codex, PostToolUse) => {
                if vote
                    .rewrite
                    .as_ref()
                    .is_some_and(|v| v.as_str() != Some(&reason))
                {
                    return Err(Invalid::Rewrite);
                }
                vote.rewrite = Some(reason.into())
            }
            (Dialect::Codex, PreCompact) => vote.block = Some(reason),
            (_, SessionStart | UserPromptSubmit | PreToolUse | PostToolUse | Stop) => {
                vote.halt = Some(reason)
            }
            _ => {}
        }
    }
    if matches!(
        e,
        SessionStart | UserPromptSubmit | PreToolUse | PostToolUse | Stop
    ) {
        vote.message = obj["systemMessage"]
            .as_str()
            .map(|s| bounded(s, CONTEXT_LIMIT));
    }
    if let Some(s) = specific {
        if s["hookEventName"] != json!(e) {
            return Err(invalid());
        }
        let o = s.as_object().ok_or_else(invalid)?;
        for (k, v) in o {
            match k.as_str() {
                "hookEventName" => {}
                "additionalContext"
                    if matches!(
                        e,
                        SessionStart | UserPromptSubmit | PreToolUse | PostToolUse | Stop
                    ) =>
                {
                    append(&mut vote.context, v.as_str().ok_or_else(invalid)?)
                }
                "updatedPrompt"
                    if d == Dialect::Native && e == UserPromptSubmit && v.is_string() =>
                {
                    vote.rewrite = Some(v.clone())
                }
                "permissionDecisionReason" if e == PreToolUse && v.is_string() => {}
                "permissionDecision" if e == PreToolUse => match v.as_str() {
                    Some("deny") => {
                        if d == Dialect::Codex
                            && s["permissionDecisionReason"]
                                .as_str()
                                .is_none_or(|s| s.trim().is_empty())
                        {
                            return Err(invalid());
                        }
                        vote.block = Some(bounded(
                            s["permissionDecisionReason"]
                                .as_str()
                                .unwrap_or("denied by hook"),
                            CONTEXT_LIMIT,
                        ))
                    }
                    Some("ask") if d != Dialect::Codex => {
                        vote.ask = Some(bounded(
                            s["permissionDecisionReason"]
                                .as_str()
                                .unwrap_or("requested by hook"),
                            CONTEXT_LIMIT,
                        ))
                    }
                    Some("allow") if d != Dialect::Codex || s.get("updatedInput").is_some() => {}
                    _ => return Err(invalid()),
                },
                "updatedInput"
                    if e == PreToolUse
                        && (d != Dialect::Codex || s["permissionDecision"] == "allow") =>
                {
                    vote.rewrite = Some(
                        tool.ok_or(Invalid::Rewrite)?
                            .call
                            .rewrite(d, v, ctx)
                            .map_err(|_| Invalid::Rewrite)?,
                    );
                }
                "updatedToolOutput" if e == PostToolUse && d != Dialect::Codex => {
                    let t = tool.ok_or(Invalid::Rewrite)?;
                    vote.rewrite = Some(
                        t.call
                            .render(v, t.result.ok_or(Invalid::Rewrite)?.0)
                            .map_err(|_| Invalid::Rewrite)?
                            .into(),
                    );
                }
                _ => return Err(invalid()),
            }
        }
    }
    Ok(vote)
}

impl Hooks {
    pub(crate) fn has(&self, event: Event) -> bool {
        self.handlers.iter().any(|h| h.event == event)
    }
    pub(crate) fn screens(&self, call: &Call) -> bool {
        self.handlers
            .iter()
            .any(|h| h.event == Event::PostToolUse && h.matches(call.view(h.dialect).0))
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dispatch(
        &self,
        session: &HookSession,
        e: Event,
        extra: Value,
        tool: Option<ToolEvent<'_>>,
        ctx: &ToolCtx,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Outcome, ProviderError> {
        let mut outcome = Outcome::default();
        let mut replacement_reason = false;
        let start = Instant::now();
        for h in self.handlers.iter().filter(|h| h.event == e) {
            if e == Event::SessionEnd && start.elapsed() >= Duration::from_secs(3) {
                break;
            }
            let mut data = extra.clone();
            if h.dialect == Dialect::Codex && e == Event::SessionEnd {
                data["reason"] = "other".into();
            }
            if let Some(t) = &tool {
                let (name, args) = t.call.view(h.dialect);
                data["tool_name"] = name.into();
                data["tool_input"] = args;
                data["tool_use_id"] = t.id.into();
                if let Some((out, duration)) = t.result {
                    data["tool_response"] = t.call.response(h.dialect, out);
                    if h.dialect != Dialect::Codex {
                        data["duration_ms"] = duration.into();
                        data["harn_is_error"] = out.is_error.into();
                    }
                }
            }
            if !h.matches(e.subject().and_then(|k| data[k].as_str()).unwrap_or("")) {
                continue;
            }
            data["session_id"] = session.id.clone().into();
            data["transcript_path"] = json!(session.transcript);
            data["cwd"] = json!(ctx.cwd);
            data["hook_event_name"] = json!(e);
            if h.dialect != Dialect::Codex || !matches!(e, Event::SessionEnd | Event::PreCompact) {
                data["permission_mode"] = if session.interactive {
                    "default"
                } else {
                    "dontAsk"
                }
                .into();
            }
            if h.dialect == Dialect::Codex && !matches!(e, Event::SessionStart | Event::SessionEnd)
            {
                data["model"] = session.model.clone().into();
                data["turn_id"] = session.turn.clone().into();
                data.as_object_mut().unwrap().remove("custom_instructions");
            }
            if let Some(s) = &h.status_message {
                on(AgentEvent::HookMessage(
                    crate::terminal::Filter::default().push(s),
                ));
            }
            let env = Environment {
                root: &self.root,
                cwd: &ctx.cwd,
                session: &session.id,
                credentials: &ctx.credential_vars,
                hooks: self,
                cancel: &ctx.cancel,
            };
            let mut deadline = Instant::now() + Duration::from_secs(h.timeout);
            if e == Event::SessionEnd {
                deadline = deadline.min(start + Duration::from_millis(2750));
            }
            let incomplete = tool
                .as_ref()
                .and_then(|t| t.result)
                .is_some_and(|(o, _)| o.metadata.as_ref().is_some_and(|m| m["incomplete"] == true));
            // Serialize through a bounded writer, including the final newline.
            let mut bytes = Vec::new();
            let result =
                if incomplete || serde_json::to_writer(&mut Limited(&mut bytes), &data).is_err() {
                    Err(Failure::Overflow)
                } else {
                    bytes.push(b'\n');
                    runner::run(h, &env, &bytes, deadline)
                };
            let vote = match result {
                Ok(output) => decision(h, output, tool.as_ref(), ctx).map_err(|err| match err {
                    Invalid::Rewrite => (true, "invalid hook replacement"),
                    Invalid::Response => (false, "hook failed or returned an invalid response"),
                }),
                Err(Failure::ProjectTrust(err)) => return Err(ProviderError::new(err.to_string())),
                Err(Failure::Overflow) => Err((true, "hook size limit exceeded")),
                Err(Failure::Ordinary(m)) => Err((false, m)),
            };
            let mut vote = vote.unwrap_or_else(|(mandatory, msg)| {
                let mut v = Outcome::default();
                let default = e.gate() || (e == Event::PreCompact && h.dialect != Dialect::Codex);
                if (e.gate() || e == Event::PreCompact)
                    && (h.block_failure.unwrap_or(default) || mandatory && e.gate())
                {
                    v.block = Some(msg.into());
                }
                v.message = Some(format!(
                    "[harn] {:?} {}[{}][{}]: {msg}",
                    e,
                    h.file.display(),
                    h.group,
                    h.index
                ));
                v
            });
            if let Some(s) = vote.message.take() {
                on(AgentEvent::HookMessage(
                    crate::terminal::Filter::default().push(&s),
                ));
            }
            replacement_reason |=
                e == Event::PostToolUse && h.dialect == Dialect::Codex && vote.rewrite.is_some();
            outcome.combine(vote);
        }
        // The reason and the attached context can both enter one model message.
        // Structured replacements have the separate one-MiB tool-data budget.
        let reason_len = if replacement_reason {
            outcome
                .rewrite
                .as_ref()
                .and_then(Value::as_str)
                .map_or(0, str::len)
        } else {
            outcome.block.as_ref().map_or(0, String::len)
        };
        if outcome.context.len() > CONTEXT_LIMIT.saturating_sub(reason_len) {
            outcome.context = bounded(&outcome.context, CONTEXT_LIMIT.saturating_sub(reason_len));
        }
        Ok(outcome)
    }
}

struct Limited<'a>(&'a mut Vec<u8>);
impl std::io::Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() >= LIMIT - self.0.len() {
            return Err(std::io::Error::other("hook input exceeds limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
