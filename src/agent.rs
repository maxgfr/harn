mod event;
pub use event::{AgentEvent, ApprovalRequest};
/// Present a single approval request. Returning true approves this call only.
pub type ApprovalCallback = Box<dyn FnMut(&ApprovalRequest) -> bool>;
mod compaction;
mod freehand;
mod meter;
mod shell;
pub use meter::{Meter, UNKNOWN_COST};
mod hooks;
use crate::hooks::{Event as HookEvent, Hooks};
mod tool_batch;
use crate::{
    backend::Backend,
    context,
    message::{Block, Message, Role, StopReason, Usage, for_model, pending_tool_results},
    provider::{Event, ModelRef, Provider, ProviderError, Request, ToolSpec, with_retry},
    session::{Session, summary_message},
    tools::{Tool, ToolCtx, ToolOutput},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The built-in freehand prompt. `{helpers}` ends it.
const FREEHAND: &str = include_str!("prompt_freehand.md");

/// The freehand prompt's helper paragraph, shown when `HARN` is exported to bash.
const HELPERS: &str = "\n\nFor a self-contained subtask, run \"$HARN\" -q --no-session \"TASK\": a helper harn with a fresh context and your model. Its stdout is its answer and its cost counts toward yours. Run several in the background for independent work, and give each one everything it needs to know.";

pub struct Agent {
    pub backend: Backend,
    pub session_id: String,
    pub session: Option<Session>,
    pub history: Option<crate::history::History>,
    pub model: ModelRef,
    pub tools: Vec<Box<dyn Tool>>,
    pub system: String,
    frozen_system: Option<String>,
    freehand: Option<freehand::Freehand>,
    recorded_mode: Option<bool>,
    context_history: crate::session::ContextHistory,
    pub meter: Meter,
    pub messages: Vec<Message>,
    pub cwd: PathBuf,
    pub max_turns: usize,
    /// The user chose `max_turns`, so the freehand note shows the turns left.
    pub turn_limit_set: bool,
    pub cancel: Arc<AtomicBool>,
    pub max_tokens: u32,
    pub reasoning: Option<String>,
    pub tool_ctx: ToolCtx,
    pub hooks: Hooks,
    pub hook_interactive: bool,
    pub approval: Option<ApprovalCallback>,
    /// Ask before every native tool call, as if each matched an `ask` rule.
    pub ask_all: bool,
    pub hook_source: String,
    /// Lines the user typed while a turn runs; the model reads them before its
    /// next request (see `steerable`).
    pub steer: Arc<std::sync::Mutex<Vec<String>>>,
    hook_started: bool,
    hook_turn: String,
    start_context: String,
    pending_results: Option<Message>,
    /// The prompt being worked on, with the lines typed since.
    request: String,
    /// Model responses of this prompt, compactions included, for `max_turns`.
    responses: usize,
    // The start of the freehand prompt and the context path in it, kept with the
    // session so the prefix stays cached, also when the session is resumed.
    freehand_prompt: Option<(String, PathBuf)>,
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
/// `charge` records what a refused attempt cost, and fails when no other may follow.
fn stream_with_retry(
    provider: &dyn Provider,
    request: &Request,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(AgentEvent),
    charge: &mut dyn FnMut(Usage) -> Result<(), ProviderError>,
) -> Result<Message, ProviderError> {
    let mut retry = None;
    let message = with_retry(cancel, || {
        if let Some(line) = retry.take() {
            on(AgentEvent::Retry(line));
        }
        let result = provider.stream(
            request,
            &mut |event| {
                if !matches!(event, Event::Done(_)) {
                    on(AgentEvent::Provider(event.clone()));
                }
            },
            cancel,
        );
        if let Err(e) = &result
            && let Some(usage) = e.usage.as_deref()
        {
            // The answer is refused, its cost is not.
            let charged = charge(*usage);
            // Both a retry and a compaction would send more.
            if e.retryable() || e.is_context_overflow() {
                charged?;
            }
        }
        if let Err(e) = &result {
            retry = Some(match e.io_kind {
                Some(kind) => format!("[harn] retrying ({kind})…"),
                None => format!("[harn] retrying ({e})…"),
            });
        }
        result
    })?;
    on(AgentEvent::Provider(Event::Done(message.clone())));
    Ok(message)
}

fn publish_result(
    messages: &mut Vec<Message>,
    session: &Option<Session>,
    pending: &mut Option<Message>,
    id: &str,
    output: Option<ToolOutput>,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<(), ProviderError> {
    let started = output.is_some();
    let output = output.unwrap_or_else(|| ToolOutput::error("cancelled"));
    let end = started.then(|| AgentEvent::ToolEnd {
        id: id.into(),
        output: output.content.clone(),
        is_error: output.is_error,
    });
    let saved = store_results(
        messages,
        session,
        pending,
        vec![Block::ToolResult {
            call_id: id.into(),
            content: output.content,
            is_error: output.is_error,
        }],
    );
    if let Some(end) = end {
        on(end);
    }
    saved
}

fn storage_error(e: std::io::Error) -> ProviderError {
    ProviderError::new(format!("could not persist session: {e}"))
}

/// Marks the lines typed during a turn.
const STEERED: &str = "[user, while you work] ";

fn append_user(
    messages: &mut Vec<Message>,
    session: &Option<Session>,
    text: impl Into<String>,
) -> std::io::Result<()> {
    let message = Message::text(Role::User, text);
    if let Some(session) = session {
        session.append_message(&message)?;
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
    if let Some(session) = session
        && let Err(e) = session.append_message(&message)
    {
        crate::session::replay_message(messages, message.clone());
        *pending_results = Some(message);
        return Err(storage_error(e));
    }
    crate::session::replay_message(messages, message);
    Ok(())
}

impl Agent {
    pub fn attach_session(&mut self, mut session: Session) -> Result<(), ProviderError> {
        session.claim().map_err(storage_error)?;
        let ((_, messages, model, claude_id), accounting) =
            session.load_accounted().map_err(storage_error)?;
        self.end_hooks("resume", &mut |_| {});
        if !messages.is_empty() {
            self.hook_source = "resume".into();
        }
        self.session_id = session.header.id.clone();
        let freehand = self.freehand.take().is_some();
        self.recorded_mode = accounting.freehand;
        self.context_history = accounting.context;
        self.frozen_system = accounting.system;
        self.freehand_prompt = accounting.freehand_prompt;
        self.meter.turns = accounting.turns;
        self.meter.helpers = accounting.helper_totals;
        (self.meter.helpers_usd, self.meter.helpers_unknown) = accounting.helpers;
        self.meter.prompt_start = self.meter.turns.len();
        self.meter.claude_total = if self.model == model {
            accounting.claude_total
        } else {
            0.0
        };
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
        self.set_freehand(freehand)
    }

    pub fn switch_model(
        &mut self,
        model: ModelRef,
        mut backend: Backend,
    ) -> Result<(), ProviderError> {
        self.flush_pending_results()?;
        if self.model != model {
            self.meter.claude_total = 0.0;
            if let Some(session) = &self.session {
                session.append_model_change(&model).map_err(storage_error)?;
            }
        } else if let (Backend::ClaudeCode(old), Backend::ClaudeCode(new)) =
            (&self.backend, &mut backend)
        {
            new.session_id = old.session_id.clone();
        }
        if let Backend::Native(p) = &backend {
            self.max_tokens = p.default_max_tokens();
            self.tool_ctx.credential_vars = p.credential_vars().to_vec();
        }
        if matches!(backend, Backend::ClaudeCode(_)) {
            self.end_hooks("other", &mut |_| {});
            // Not a choice of mode: back on a native route, the session has its own.
            self.freehand = None;
            self.tool_ctx.freehand = false;
        } else if matches!(self.backend, Backend::ClaudeCode(_)) {
            self.hook_source = "resume".into();
        }
        if let (Some(f), Backend::Native(p)) = (&mut self.freehand, &mut backend) {
            f.estimate = None;
            p.automatic_cache(true);
        }
        self.model = model;
        self.backend = backend;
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
        let system = context::system_prompt(&cwd);
        Self::with_system(backend, model, tools, cwd, system)
    }

    /// Resume with the saved prompt, including its original environment snapshot.
    pub fn resume(&mut self, session: Session) -> Result<(), ProviderError> {
        self.attach_session(session)?;
        self.system = self
            .frozen_system
            .clone()
            .unwrap_or_else(|| context::system_prompt(&self.cwd));
        Ok(())
    }

    pub fn with_system(
        backend: Backend,
        model: ModelRef,
        tools: Vec<Box<dyn Tool>>,
        cwd: PathBuf,
        system: String,
    ) -> Self {
        let cwd = std::path::absolute(&cwd).unwrap_or(cwd);
        let max_tokens = match &backend {
            Backend::Native(p) => p.default_max_tokens(),
            _ => 8192,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let mut tool_ctx = ToolCtx::new(cwd.clone(), cancel.clone());
        if let Backend::Native(p) = &backend {
            tool_ctx.credential_vars = p.credential_vars().to_vec();
        }
        let session_id = tool_ctx
            .spool_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(crate::session::run_id);
        Self {
            backend,
            session_id,
            session: None,
            history: None,
            model,
            tools,
            system,
            frozen_system: None,
            freehand: None,
            recorded_mode: None,
            context_history: Default::default(),
            meter: Meter::default(),
            messages: vec![],
            tool_ctx,
            cwd,
            max_turns: 100,
            turn_limit_set: false,
            cancel,
            max_tokens,
            reasoning: None,
            hooks: Hooks::default(),
            hook_interactive: false,
            approval: None,
            ask_all: false,
            hook_source: "startup".into(),
            steer: Default::default(),
            hook_started: false,
            hook_turn: String::new(),
            start_context: String::new(),
            pending_results: None,
            request: String::new(),
            responses: 0,
            freehand_prompt: None,
        }
    }

    /// The prompt of the session. It stays as it was, or the provider's cache would be
    /// lost, except for the sandbox and the tools: a resumed session can have others.
    fn request_system(&mut self, tools: &[ToolSpec]) -> Result<String, ProviderError> {
        let names: Vec<_> = tools.iter().map(|t| t.name.as_str()).collect();
        let mut system = match &self.frozen_system {
            Some(system) => context::for_tools(system, &names),
            None => {
                let mut system = self.system.clone();
                if system.starts_with(context::PROMPT) {
                    let custom = &self.hooks.customization;
                    let base = custom.system.clone();
                    let base = base.unwrap_or_else(|| context::base_prompt(&names));
                    let base = format!("{base}{}", custom.append);
                    system.replace_range(..context::PROMPT.len(), &base);
                }
                system
            }
        };
        let sandboxed = |network| {
            format!(
                "Shell commands run in a sandbox: writes are limited to the workspace and temp dirs; network is {network}.\n"
            )
        };
        for line in ["on", "off"].map(sandboxed) {
            if let Some(at) = system.rfind(&line) {
                system.replace_range(at..at + line.len(), "");
            }
        }
        if let Some(policy) = &self.tool_ctx.sandbox {
            let at = system
                .rfind("\n</environment>\n")
                .map_or(system.len(), |pos| pos + 1);
            let network = if policy.network { "on" } else { "off" };
            system.insert_str(at, &sandboxed(network));
        }
        if self.frozen_system.as_ref() == Some(&system) {
            return Ok(system);
        }
        if let Some(s) = &self.session {
            s.append_system(&system).map_err(storage_error)?;
        }
        self.frozen_system = Some(system.clone());
        Ok(system)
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

    fn record_prompt(&self, text: &str) -> Result<(), ProviderError> {
        if let Some(history) = &self.history {
            history
                .record(
                    &self.cwd,
                    self.session.as_ref().map(|s| s.header.id.as_str()),
                    self.model.to_string(),
                    text,
                )
                .map_err(|e| ProviderError::new(format!("could not save prompt history: {e}")))?;
        }
        Ok(())
    }

    fn append_user(&mut self, text: impl Into<String>) -> Result<(), ProviderError> {
        append_user(&mut self.messages, &self.session, text).map_err(storage_error)
    }

    /// Whether typed lines reach the model mid-turn: only on native routes and
    /// never past a `UserPromptSubmit` hook, which screens every submission.
    pub fn steerable(&self) -> bool {
        matches!(self.backend, Backend::Native(_)) && !self.hooks.has(HookEvent::UserPromptSubmit)
    }

    /// Move the lines queued in `steer` into the conversation.
    pub(super) fn take_steering(&mut self) -> Result<(), ProviderError> {
        if !self.steerable() {
            return Ok(());
        }
        let lines = std::mem::take(&mut *self.steer.lock().unwrap_or_else(|e| e.into_inner()));
        for line in lines {
            let line = format!("{STEERED}{line}");
            self.request.push('\n');
            self.request.push_str(&line);
            self.append_user(line)?;
        }
        Ok(())
    }

    /// Add a harn note for the model to read with the next prompt.
    pub fn note(&mut self, text: &str) -> Result<(), ProviderError> {
        self.append_user(format!("[harn] {text}"))
    }

    pub fn prompt(
        &mut self,
        text: impl Into<String>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.begin_meter()?;
        let text = text.into();
        let text = if matches!(self.backend, Backend::Native(_)) {
            self.screen_prompt(text, on)?
        } else {
            // One-shot Claude CLI calls also accept slash commands directly.
            let name = text
                .split_once(char::is_whitespace)
                .map_or(text.as_str(), |(name, _)| name);
            if !crate::customization::is_builtin(name) {
                self.record_prompt(&text)?;
            }
            context::expand_skill(&self.cwd, &text).unwrap_or(text)
        };
        let mut content = vec![Block::Text { text: text.clone() }];
        if matches!(self.backend, Backend::Native(_)) {
            let images = context::prompt_images(&self.cwd, &text);
            content.extend(images.map_err(|e| ProviderError::new(e.to_string()))?);
        }
        // Cancelled before anything was sent: the model must not act on it later.
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let message = Message::new(Role::User, content);
        if let Some(session) = &self.session {
            session.append_message(&message).map_err(storage_error)?;
        }
        self.messages.push(message);
        self.request = text.clone();
        match &mut self.backend {
            Backend::Native(_) => {}
            Backend::ClaudeCode(backend) => {
                let previous = backend.session_id.clone();
                let prompt = if previous.is_none() && self.messages.len() > 1 {
                    let mut history =
                        for_model(&self.messages[..self.messages.len() - 1], &self.model);
                    for message in &mut history {
                        if let Some(replay) = &mut message.replay {
                            replay.raw_arguments.clear();
                        }
                    }
                    crate::message::strip_images(&mut history);
                    format!(
                        "Previous conversation (for context):\n{}\n\nCurrent user request:\n{text}",
                        serde_json::to_string(&history)
                            .map_err(|_| ProviderError::new("could not encode handoff"))?
                    )
                } else {
                    // The CLI has its own copy of the conversation, without the latest notes.
                    let before = self.messages[..self.messages.len() - 1].iter().rev();
                    let mut parts: Vec<_> = before
                        .take_while(|m| m.role == Role::User)
                        .filter_map(|m| m.content.first().and_then(Block::note))
                        .collect();
                    parts.reverse();
                    // A slash command has to come first.
                    let at = if text.starts_with('/') {
                        0
                    } else {
                        parts.len()
                    };
                    parts.insert(at, &text);
                    parts.join("\n\n")
                };
                backend.effort = self.reasoning.clone();
                backend.budget_usd = self.meter.budget_left();
                let result = backend.prompt(&self.model, &self.cwd, &prompt, &self.cancel, on);
                let failed = backend.failed.take();
                if backend.session_id != previous
                    && let (Some(session), Some(id)) = (&self.session, &backend.session_id)
                {
                    session.append_claude_session(id).map_err(storage_error)?;
                }
                // A failed prompt was paid for too.
                let (turn, failure) = match (result, failed) {
                    (Ok(turn), _) => (turn, None),
                    (Err(e), Some(turn)) => (*turn, Some(e)),
                    (Err(e), None) => {
                        on(AgentEvent::Error(e.to_string()));
                        return Err(e);
                    }
                };
                let usage = turn.message.usage.unwrap_or_default();
                if previous != backend.session_id {
                    self.meter.claude_total = 0.0;
                }
                // A cancelled prompt reports no total. The next one includes its cost.
                let cancelled = turn.message.stop_reason == Some(StopReason::Aborted);
                let cost = turn
                    .cost
                    .or_else(|| cancelled.then_some(self.meter.claude_total));
                self.save_assistant(turn.message, cost)?;
                let input = usage.total_input();
                let status = format!(
                    "turn 1 · top-level in {} (cache {}) · out {}",
                    compact(input),
                    compact(usage.cache_read),
                    compact(usage.output)
                );
                let metered = self.end_turn(1, usage, None, status, on);
                if let Some(e) = failure {
                    on(AgentEvent::Error(e.to_string()));
                    return Err(e);
                }
                return metered;
            }
        };
        let result = self.native_turns(on);
        self.sync_context().map_err(storage_error)?;
        result
    }

    fn stream_request(
        &mut self,
        req: &mut Request,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Message, ProviderError> {
        let Backend::Native(provider) = &self.backend else {
            unreachable!()
        };
        let provider = provider.as_ref();
        let mut charge = meter::charge(&mut self.meter, &self.session, &self.model, provider);
        let native_filter = provider.filters_history();
        req.messages = if native_filter {
            std::mem::take(&mut self.messages)
        } else {
            for_model(&self.messages, &self.model)
        };
        let result = stream_with_retry(provider, req, &self.cancel, on, &mut charge);
        if native_filter {
            self.messages = std::mem::take(&mut req.messages);
        }
        result
    }

    /// The runtime prompt replaces the default base; SYSTEM.md still replaces it
    /// and APPEND_SYSTEM.md parts still follow it.
    fn freehand_text(&self, context_path: &std::path::Path) -> String {
        let notes_path = context::notes_path(&self.cwd).ok();
        let notes = notes_path.as_deref().map(context::notes_block);
        let notes_path = notes_path.map_or("(unavailable: HOME is not set)".into(), |p| {
            p.to_string_lossy().into_owned()
        });
        let helpers = if self.offers_helpers() { HELPERS } else { "" };
        let custom = &self.hooks.customization;
        let base = match &custom.system {
            Some(text) => text.clone(),
            None => FREEHAND
                .replace("{context_path}", &context_path.to_string_lossy())
                .replace("{notes_path}", &notes_path)
                .replace("{helpers}", helpers),
        };
        format!("{base}{}{}", custom.append, notes.unwrap_or_default())
    }

    /// Helpers are offered only when the embedder exports `HARN`.
    fn offers_helpers(&self) -> bool {
        self.tool_ctx.extra_env.iter().any(|(k, _)| k == "HARN")
    }

    /// What a saved freehand prompt says of helpers, as this run has them.
    fn freehand_now(&self, saved: &str) -> String {
        match (saved.contains(HELPERS), self.offers_helpers()) {
            (true, false) => saved.replacen(HELPERS, "", 1),
            (false, true) => {
                // The end of the built-in prompt. SYSTEM.md has no word on helpers.
                let last = FREEHAND.rsplit("{notes_path}").next().unwrap_or_default();
                let last = last.trim_end().trim_end_matches("{helpers}");
                saved.replacen(last, &format!("{last}{HELPERS}"), 1)
            }
            _ => saved.into(),
        }
    }

    fn native_turns(&mut self, on: &mut dyn FnMut(AgentEvent)) -> Result<(), ProviderError> {
        self.tool_ctx.cwd = self.cwd.clone();
        self.tool_ctx.cancel = self.cancel.clone();
        let mut cumulative = Usage::default();
        let mut stop_active = false;
        let mut continuations = 0;
        let mut truncated_turns = 0;
        let mut specs: Vec<_> = self.tools.iter().map(|t| t.spec()).collect();
        let indices: std::collections::HashMap<_, _> = specs
            .iter()
            .enumerate()
            .filter(|(_, s)| self.freehand.is_none() || s.name == "bash")
            .map(|(i, s)| (s.name.clone(), i))
            .collect();
        let mut system = self.request_system(&specs)?;
        if let Some(f) = &self.freehand {
            specs.retain(|s| s.name == "bash");
            let bash = specs.first_mut().ok_or_else(|| {
                ProviderError::new("freehand mode requires bash in the selected tools")
            })?;
            bash.description = "Runs bash -lc in the workdir and returns combined stdout+stderr with the exit code. Choose timeout_s in seconds (1–86400, default 120). A timeout kills the process group. Start a long job detached with nohup CMD > LOG 2>&1 & and read LOG later.".into();
            #[cfg(target_os = "linux")]
            if self.tool_ctx.sandbox.is_some() {
                bash.description.push_str(
                    " The Linux PID sandbox ends background jobs when the command exits.",
                );
            }
            let path = &f.paths[0];
            // A resumed session keeps its prompt, except for what this run changes.
            let text = match &self.freehand_prompt {
                Some((text, old)) => self.freehand_now(text).replacen(
                    &*old.to_string_lossy(),
                    &path.to_string_lossy(),
                    1,
                ),
                None => self.freehand_text(path),
            };
            // Another path alone comes from a temporary directory: it is not worth a record.
            let saved = self.freehand_prompt.as_ref();
            if saved.is_none_or(|(old, _)| old.contains(HELPERS) != text.contains(HELPERS))
                && let Some(session) = &self.session
            {
                session
                    .append_freehand_prompt(&text, path)
                    .map_err(storage_error)?;
            }
            self.freehand_prompt = Some((text.clone(), path.clone()));
            let end = system.find("\n<skills>\n").unwrap_or(system.len());
            system.replace_range(..end, &text);
        }
        let mut req = Request {
            system,
            session_id: self.session_id.clone(),
            messages: vec![],
            tools: specs,
            max_tokens: self.max_tokens,
            reasoning: self.reasoning.clone(),
        };
        self.responses = 0;
        while self.responses < self.max_turns {
            self.responses += 1;
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            // Helpers of the last commands may have used up the budget.
            self.check_budget()?;
            self.hooks
                .check_trust()
                .map_err(|e| ProviderError::new(e.to_string()))?;
            let start = self.meter.turns.len();
            let result = self.next_response(&mut req, on);
            // A compaction on the way was a response too.
            let turn = self.responses;
            for summary in &self.meter.turns[start..] {
                cumulative += summary.usage.unwrap_or_default();
            }
            let assistant = match result {
                Ok(mut m) => {
                    self.complete_usage(&req, &mut m);
                    m
                }
                Err(_) if self.cancel.load(Ordering::Relaxed) => return Ok(()),
                Err(e) => {
                    on(AgentEvent::Error(e.to_string()));
                    return Err(e);
                }
            };
            let usage = assistant.usage.unwrap_or_default();
            cumulative += usage;
            let input = usage.total_input();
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
                // Keep the billed usage even though the reply stays out of history.
                self.record_summary_usage(&assistant, None)?;
                let e = ProviderError::new("provider returned an invalid tool call");
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            self.save_assistant(assistant, None)?;
            if let Some(f) = &mut self.freehand {
                f.status = Some(context_tokens);
                f.turn = turn;
                f.estimate = (context_tokens > 0).then_some((self.messages.len(), context_tokens));
            }
            self.end_turn(turn, cumulative, Some(context_tokens), status, on)?;
            let cancelled =
                self.cancel.load(Ordering::Relaxed) || stop == Some(StopReason::Aborted);
            if !cancelled && stop == Some(StopReason::Length) && !calls.is_empty() {
                let limit = if self.model.provider == "chatgpt" {
                    "server-controlled max_tokens".into()
                } else {
                    format!("max_tokens={}", req.max_tokens)
                };
                let example = if indices.contains_key("write") && indices.contains_key("edit") {
                    "write a shorter file, then use edit to append"
                } else {
                    "write a long file with several commands"
                };
                let content = format!(
                    "[harn] this tool call was cut off by the output limit ({limit}) before its arguments were complete; retry with smaller pieces (e.g. {example})"
                );
                let results = calls
                    .into_iter()
                    .map(|(call_id, _, _)| Block::ToolResult {
                        call_id,
                        content: content.clone(),
                        is_error: true,
                    })
                    .collect();
                store_results(
                    &mut self.messages,
                    &self.session,
                    &mut self.pending_results,
                    results,
                )?;
                truncated_turns += 1;
                if truncated_turns == 3 {
                    return Err(ProviderError::new("output limit reached during tool calls"));
                }
                continuations = 0;
                continue;
            }
            truncated_turns = 0;
            let failed = stop == Some(StopReason::Error);
            let incomplete = stop != Some(StopReason::ToolUse) && !calls.is_empty();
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
                    "provider did not complete tool calls"
                });
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            if calls.is_empty() {
                if stop == Some(StopReason::ToolUse) {
                    return Err(ProviderError::new(
                        "provider requested tools without a completed call",
                    ));
                }
                if stop == Some(StopReason::Length) && continuations < 2 {
                    continuations += 1;
                    self.append_user(
                        "[harn] Your response was cut off by the output limit; continue.",
                    )?;
                    continue;
                }
                if stop == Some(StopReason::Length) {
                    return Err(ProviderError::new(
                        "answer incomplete after two output-limit continuations",
                    ));
                }
                if let Some(text) = self.stop_hook(stop_active, on)? {
                    stop_active = true;
                    self.append_user(text)?;
                    continue;
                }
                return Ok(());
            }
            continuations = 0;
            if self.ask_all
                || !self.hooks.rules.is_empty()
                || self.hooks.has(HookEvent::PreToolUse)
                || self.hooks.has(HookEvent::PostToolUse)
            {
                let mut halt = None;
                for call in &calls {
                    if halt.is_none() {
                        halt = self.share_budget().err();
                    }
                    let started = halt.is_none() && !self.cancel.load(Ordering::Acquire);
                    let output = started.then(|| {
                        self.hooked_call(call, indices.get(&call.1).copied(), &mut halt, on)
                            .unwrap_or_else(|e| {
                                halt = Some(e);
                                ToolOutput::error("tool result withheld by hook")
                            })
                    });
                    publish_result(
                        &mut self.messages,
                        &self.session,
                        &mut self.pending_results,
                        &call.0,
                        output,
                        on,
                    )?;
                }
                if let Some(e) = halt {
                    return Err(e);
                }
                continue;
            }
            let read = indices
                .get("read")
                .filter(|_| calls.len() > 1 && calls.iter().all(|(_, name, _)| name == "read"))
                .copied()
                .filter(|&i| self.tools[i].concurrent_read().is_some());
            let batch_size = if read.is_some() { 8 } else { 1 };
            for batch in calls.chunks(batch_size) {
                // The last command may have started a helper.
                if let Err(e) = self.share_budget() {
                    self.flush_pending_results()?;
                    return Err(e);
                }
                let read = read.and_then(|i| self.tools[i].concurrent_read());
                let outputs = tool_batch::run(
                    batch,
                    |name| indices.get(name).map(|&i| self.tools[i].as_ref()),
                    read,
                    &self.tool_ctx,
                    self.session.as_ref(),
                    on,
                )?;
                for ((id, _, _), output) in batch.iter().zip(outputs) {
                    publish_result(
                        &mut self.messages,
                        &self.session,
                        &mut self.pending_results,
                        id,
                        output,
                        on,
                    )?;
                }
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
        }
        let e = self.turn_limit();
        on(AgentEvent::Error(e.to_string()));
        Err(e)
    }

    fn turn_limit(&self) -> ProviderError {
        ProviderError::new(format!("maximum turns ({}) reached", self.max_turns))
    }
}

#[cfg(test)]
mod tests;
