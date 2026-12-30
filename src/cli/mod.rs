mod args;
mod doctor;
mod editor;
mod history;
mod hooks;
mod keys;
mod markdown;
mod mcp;
mod models;
mod output;
mod repl;
mod sessions;
mod shell;
mod signals;
mod ui;
mod undo;
mod usage;

use args::{Options, Result};
use harn::{
    agent::{Agent, AgentEvent},
    auth::{self, Store},
    backend::{Backend, claude_code::ClaudeCode},
    config::Config,
    provider::{ModelRef, from_model_ref_with_account},
    session::Session,
    tools,
};
use signals::Signals;
use std::{
    io::{self, IsTerminal, Read},
    path::Path,
    process::ExitCode,
    sync::{Arc, Mutex},
};

/// Show (path on stderr, text on stdout) or with `rm` delete the notes the
/// model keeps for the project that contains `cwd`.
fn notes(cwd: &Path, arg: &str, json: bool) -> Result<()> {
    let path = harn::context::notes_path(cwd)?;
    let shown = harn::terminal::stderr(&path.display().to_string());
    match arg {
        "" => match std::fs::read_to_string(&path) {
            Ok(text) => {
                eprintln!("Notes: {shown}");
                let end = if text.is_empty() || text.ends_with('\n') {
                    ""
                } else {
                    "\n"
                };
                // Standard output is for events then.
                if json {
                    eprint!("{}{end}", harn::terminal::stderr(&text));
                } else {
                    print!("{}{end}", harn::terminal::stdout(&text));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                eprintln!("No notes yet. In freehand mode the model keeps them at {shown}");
            }
            Err(e) => return Err(e.into()),
        },
        "rm" => match std::fs::remove_file(&path) {
            Ok(()) => eprintln!("Removed {shown}"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => eprintln!("No notes to remove"),
            Err(e) => return Err(e.into()),
        },
        _ => return Err("usage: notes [rm]".into()),
    }
    Ok(())
}

fn list_skills(cwd: &Path, mut out: impl io::Write) -> Result<()> {
    for s in harn::context::skills(cwd) {
        let line = format!(
            "/{}  {}  [{}] {}",
            s.name,
            s.description,
            s.scope,
            s.path.display()
        );
        let line = match s.shadowed_by {
            Some(path) => format!("{line} (shadowed by {})", path.display()),
            None => line,
        };
        writeln!(out, "{}", harn::terminal::Filter::default().push(&line))?;
    }
    Ok(())
}

fn make_backend(model: &ModelRef, config: &Config, opts: &Options) -> Result<Backend> {
    if model.provider == "claude-code" {
        let mut claude = config.claude_code.clone();
        if let Some(mode) = &opts.permission_mode {
            claude.permission_mode = mode.clone();
        }
        Ok(Backend::ClaudeCode(ClaudeCode::new(
            claude,
            opts.strip_api_key,
        )))
    } else {
        let setup_error = |message: &str| {
            format!(
                "{message}\nGet started with an API key (ANTHROPIC_API_KEY, OPENAI_API_KEY or OPENROUTER_API_KEY, or harn key set PROVIDER), harn login chatgpt, or -m claude-code/sonnet (signed-in Claude CLI)."
            )
        };
        if model.provider == "chatgpt" {
            let info = Store::from_env()?
                .sign_in_status(opts.account.as_deref())
                .map_err(|e| setup_error(&e.to_string()))?;
            if !info.as_ref().is_some_and(|s| s.signed_in) {
                return Err(setup_error("ChatGPT sign-in required").into());
            }
            if !info.is_some_and(|s| s.plan_scope) {
                return Err(setup_error("ChatGPT plan usage is not enabled").into());
            }
        }
        from_model_ref_with_account(model, config, opts.account.as_deref())
            .map(Backend::Native)
            .map_err(|e| setup_error(&e.to_string()).into())
    }
}

/// A terminal for the full-screen picker, when input and output are styled terminals.
fn picker() -> Option<editor::Tty> {
    (repl::use_editor() && ui::rich())
        .then(|| editor::Tty::new(Signals::detached()).ok())
        .flatten()
}

#[derive(Clone, Copy, PartialEq)]
enum SandboxMode {
    Off,
    Workspace,
    BestEffort,
}

impl SandboxMode {
    fn resolve(opts: &Options, config: &Config) -> Result<Self> {
        let env = std::env::var_os("HARN_SANDBOX");
        let value = match opts.sandbox.as_deref() {
            Some(cli) => cli,
            None => match env.as_ref() {
                Some(env) => env.to_str().ok_or("invalid HARN_SANDBOX")?,
                None => config.sandbox.as_deref().unwrap_or("off"),
            },
        };
        match value {
            "off" if !opts.no_network && config.network != Some(false) => Ok(Self::Off),
            "workspace" | "off" => Ok(Self::Workspace),
            "best-effort" => Ok(Self::BestEffort),
            _ => Err("sandbox must be off, workspace or best-effort".into()),
        }
    }

    fn policy(self, ctx: &tools::ToolCtx, network: bool) -> Result<Option<harn::sandbox::Policy>> {
        if self == Self::Off {
            return Ok(None);
        }
        match harn::sandbox::Policy::workspace(
            &ctx.cwd,
            &ctx.spool_dir,
            network,
            std::env::current_exe()?,
        ) {
            Ok(policy) => Ok(Some(policy)),
            Err(e) if self == Self::BestEffort => {
                output::status(&format!(
                    "[harn] sandbox unavailable ({e}); running native tools without confinement"
                ))?;
                Ok(None)
            }
            Err(e) => Err(format!("cannot enable workspace sandbox: {e}").into()),
        }
    }
}

struct App {
    opts: Options,
    config: Config,
    model: ModelRef,
    reasoning: Option<String>,
    warned_claude_freehand: bool,
    warned_claude_sandbox: bool,
    sandbox: SandboxMode,
    network: bool,
    pending_session: Option<Session>,
    pending_hooks: Option<harn::hooks::Hooks>,
    history: Option<harn::history::History>,
    agent: Option<Agent>,
    signals: Arc<Signals>,
    hook_root: std::path::PathBuf,
    hook_source: String,
    hook_notes: Vec<String>,
    user_hooks_only: bool,
    interactive: bool,
    undo: Option<undo::Undo>,
    /// Shift+Tab ask mode: approve every native tool call.
    ask_all: bool,
    /// Clear display (default): hide successful tool calls and turn meters.
    clear: bool,
    /// How many harn runs started this one through `$HARN` (0 for the user's).
    depth: usize,
    /// Lines typed during a turn, shared with every agent of this session.
    steer: Arc<Mutex<Vec<String>>>,
    /// Text the next prompt starts with.
    draft: String,
}

/// Deepest helper run: a helper may start helpers, theirs may not.
const MAX_DEPTH: usize = 2;

/// A transcript's runtime mode. Conversations from before mode records used tools.
fn session_mode(session: &Session) -> Result<Option<bool>> {
    Ok(match session.recorded_mode()? {
        None if !session.load()?.1.is_empty() => Some(false),
        mode => mode,
    })
}

fn freehand(mode: &str) -> Result<bool> {
    match mode {
        "freehand" => Ok(true),
        "tools" | "default" => Ok(false),
        _ => Err("mode must be freehand or tools".into()),
    }
}

impl App {
    fn native_hooks(&mut self) -> Result<&harn::hooks::Hooks> {
        let current = self
            .agent
            .as_ref()
            .map(|a| &a.hooks)
            .or(self.pending_hooks.as_ref());
        let reload = match current {
            Some(set) if self.user_hooks_only => set.root.as_os_str().is_empty(),
            Some(set) => set.needs_reload()?,
            None => true,
        };
        if reload {
            let set = hooks::activate(
                &self.config,
                &self.hook_root,
                self.interactive,
                &mut self.user_hooks_only,
            )?;
            let mut notes = set.diagnostics.clone();
            if set.trust_state == "untrusted"
                && harn::hooks::trust::has_customizations(&self.hook_root)
            {
                notes.push(format!("[harn] project hooks/config in {} are not trusted; run harn trust to enable them",self.hook_root.display()));
            }
            for note in notes {
                if !self.hook_notes.contains(&note) {
                    output::status(&note)?;
                    self.hook_notes.push(note);
                }
            }
            if let Some(agent) = &mut self.agent {
                agent.hooks = set;
            } else {
                self.pending_hooks = Some(set);
            }
        }
        Ok(self
            .agent
            .as_ref()
            .map(|a| &a.hooks)
            .or(self.pending_hooks.as_ref())
            .unwrap())
    }

    fn ensure_agent(&mut self) -> Result<&mut Agent> {
        if self.model.provider != "claude-code" {
            self.native_hooks()?;
        }
        if self.agent.is_none() {
            let backend = make_backend(&self.model, &self.config, &self.opts)?;
            let tools = tools::select(self.opts.tool_list())?;
            let cwd = self.opts.cwd.clone();
            let mut agent = if self.pending_session.is_some() {
                Agent::with_system(backend, self.model.clone(), tools, cwd, String::new())
            } else {
                Agent::with_backend(backend, self.model.clone(), tools, cwd)
            };
            if matches!(agent.backend, Backend::Native(_)) {
                agent.tool_ctx.sandbox = self.sandbox.policy(&agent.tool_ctx, self.network)?;
            }
            agent.meter.max_cost_usd = self.opts.max_cost.or(self.config.max_cost_usd);
            agent.meter.report_file = std::env::var_os("HARN_COST_FILE").map(Into::into);
            agent.steer = self.steer.clone();
            agent.history = self.history.clone();
            agent.max_turns = self.opts.max_turns;
            agent.turn_limit_set = self.opts.max_turns_set;
            if let Some(n) = self.opts.max_tokens.or(self.config.max_tokens) {
                agent.max_tokens = n.get();
            }
            if self.interactive {
                agent.approval = hooks::approval(self.signals.cancel.clone());
                agent.ask_all = self.ask_all;
                agent.hook_interactive = agent.approval.is_some();
            }
            agent.hook_source = self.hook_source.clone();
            agent.reasoning = self.reasoning.clone();
            agent.cancel = self.signals.cancel.clone();
            if let Some(session) = self.pending_session.take() {
                agent.resume(session)?;
            } else if !self.opts.no_session {
                agent.attach_session(Session::create(&self.opts.cwd, &self.model)?)?;
            }
            // Next to the transcript, a later run still finds the last word of a helper,
            // also when it can start none itself.
            agent.meter.helpers_file = agent.session.as_ref().map(Session::helpers_file);
            if matches!(agent.backend, Backend::Native(_)) {
                self.helper_env(&mut agent);
            }
            self.agent = Some(agent);
        }
        let agent = self.agent.as_mut().unwrap();
        if let Some(set) = self.pending_hooks.take() {
            agent.hooks = set;
        }
        let priced = self.opts.freehand
            || !self.opts.quiet
            || self.opts.json
            || std::env::var_os("HARN_COST_FILE").is_some()
            || agent.meter.max_cost_usd.is_some();
        if priced && !agent.meter.prices.configured() {
            agent.meter.prices =
                harn::pricing::Prices::new(&self.config, harn::config::harn_home()?);
        }
        agent.set_freehand(self.opts.freehand)?;
        Ok(agent)
    }

    fn session(&self) -> Option<&Session> {
        self.agent
            .as_ref()
            .and_then(|a| a.session.as_ref())
            .or(self.pending_session.as_ref())
    }

    fn session_id(&self) -> Option<&str> {
        self.session().map(|s| s.header.id.as_str())
    }

    fn resume_session(&mut self, mut session: Session) -> Result<()> {
        if self.session_id() == Some(session.header.id.as_str()) {
            return Err("already in this conversation".into());
        }
        if session.header.cwd.canonicalize()? != self.opts.cwd {
            return Err(format!(
                "that conversation belongs to {}; run harn -r {} there",
                session.header.cwd.display(),
                session.header.id
            )
            .into());
        }
        session.claim()?;
        let (_, messages, model, _) = session.load()?;
        // Like at startup, an explicit mode or tool list wins over the recorded mode.
        if self.opts.tools.is_none()
            && self.opts.mode.is_none()
            && let Some(mode) = session_mode(&session)?
        {
            self.opts.freehand = mode;
        }
        self.leave("other")?;
        self.hook_source = "resume".into();
        self.model = model;
        eprintln!(
            "Resumed {} ({} messages, {}, {} mode)",
            session.header.id,
            messages.len(),
            harn::terminal::stderr(&self.model.to_string()),
            if self.opts.freehand {
                "freehand"
            } else {
                "tools"
            }
        );
        self.pending_session = Some(session);
        Ok(())
    }

    /// Let bash start helper runs: `$HARN` and the model, depth, budget and the
    /// file their costs come back through. Past `MAX_DEPTH` only the depth is set.
    fn helper_env(&self, agent: &mut Agent) {
        let mut env = vec![("HARN_DEPTH".to_string(), (self.depth + 1).to_string())];
        // The first helper to finish creates the spool directory.
        let spool = &agent.tool_ctx.spool_dir;
        // The sandbox of the shell keeps a helper from harn's home, and maybe from
        // the network. It could not start there.
        let room =
            self.depth < MAX_DEPTH && spool.is_absolute() && agent.tool_ctx.sandbox.is_none();
        if let (true, Ok(exe)) = (room, std::env::current_exe()) {
            let file = agent.meter.helpers_file.clone();
            let file = file.unwrap_or_else(|| spool.join("helpers.cost"));
            env.push(("HARN".into(), exe.to_string_lossy().into_owned()));
            env.push(("HARN_MODEL".into(), agent.model.to_string()));
            env.push(("HARN_COST_FILE".into(), file.to_string_lossy().into_owned()));
            if let Some(account) = &self.opts.account {
                env.push(("HARN_ACCOUNT".into(), account.clone()));
            }
            if let Some(max) = agent.meter.max_cost_usd {
                env.push(("HARN_MAX_COST".into(), max.to_string()));
            }
            // Helpers share this run's home (saved keys, config, prices).
            for name in ["HARN_HOME", "HARN_OFFLINE"] {
                if let Ok(value) = std::env::var(name) {
                    env.push((name.into(), value));
                }
            }
            agent.meter.helpers_file = Some(file);
        }
        agent.tool_ctx.extra_env = env;
    }

    fn switch_model(&mut self, name: &str) -> Result<()> {
        let model = self.config.resolve_model(name)?;
        if let Some(mut agent) = self.agent.take() {
            let switched = self.switch_agent(&mut agent, &model);
            self.agent = Some(agent);
            switched?;
        } else if let Some(session) = &self.pending_session
            && session.load()?.2 != model
        {
            session.append_model_change(&model)?;
        }
        self.model = model;
        eprintln!("Model: {}", harn::terminal::stderr(&self.model.to_string()));
        Ok(())
    }

    fn switch_agent(&self, agent: &mut Agent, model: &ModelRef) -> Result<()> {
        let backend = make_backend(model, &self.config, &self.opts)?;
        let policy = if matches!(backend, Backend::Native(_))
            && matches!(agent.backend, Backend::ClaudeCode(_))
            && agent.tool_ctx.sandbox.is_none()
        {
            self.sandbox.policy(&agent.tool_ctx, self.network)?
        } else {
            agent.tool_ctx.sandbox.clone()
        };
        if matches!(backend, Backend::ClaudeCode(_)) {
            agent.end_hooks("other", &mut hook_status);
        }
        agent.switch_model(model.clone(), backend)?;
        agent.tool_ctx.sandbox = policy;
        if matches!(agent.backend, Backend::Native(_)) {
            self.helper_env(agent);
        }
        if let Some(n) = self.opts.max_tokens.or(self.config.max_tokens) {
            agent.max_tokens = n.get();
        }
        Ok(())
    }

    /// Select the native runtime mode and record it, so a resume without another
    /// prompt keeps it too.
    fn set_mode(&mut self, freehand: bool) -> Result<()> {
        if self.opts.freehand != freehand
            && self.model.provider != "claude-code"
            && let Some(session) = self.session()
        {
            // Reading the transcript also repairs it, which an open conversation does itself.
            let started = match &self.agent {
                Some(agent) => !agent.messages.is_empty(),
                None => !session.load()?.1.is_empty(),
            };
            if started {
                session.append_mode(freehand)?;
            }
        }
        self.opts.freehand = freehand;
        Ok(())
    }

    fn set_reasoning(&mut self, level: &str) -> Result<()> {
        harn::config::validate_reasoning(level)?;
        self.reasoning = Some(level.into());
        if let Some(agent) = &mut self.agent {
            agent.reasoning = self.reasoning.clone();
        }
        eprintln!("Reasoning: {level}");
        Ok(())
    }

    /// Close the conversation before another one takes its place.
    fn leave(&mut self, reason: &str) -> Result<()> {
        if let Some(agent) = &mut self.agent {
            // Helpers may have finished since the last turn.
            agent.collect_helpers()?;
            agent.end_hooks(reason, &mut hook_status);
        }
        self.agent = None;
        // /undo and /diff are about the last turn of this conversation.
        self.undo = None;
        Ok(())
    }

    fn new_session(&mut self) -> Result<()> {
        let session = if self.opts.no_session {
            None
        } else {
            // Hold it from now on, so nothing removes it before the first prompt.
            let mut session = Session::create(&self.opts.cwd, &self.model)?;
            session.claim()?;
            Some(session)
        };
        self.leave("clear")?;
        self.hook_source = "clear".into();
        self.pending_session = session;
        eprintln!("New conversation");
        Ok(())
    }

    /// Run a turn while the terminal watches for Esc and typed lines.
    fn watched_turn(
        &mut self,
        tty: Option<&mut editor::Tty>,
        text: &str,
        compact: bool,
    ) -> Result<ExitCode> {
        let Some(tty) = tty else {
            return self.turn(text, compact);
        };
        let steerable = !compact
            && self
                .agent
                .as_ref()
                .map_or(self.model.provider != "claude-code", |a| a.steerable());
        let steer = self.steer.clone();
        let turn = tty.watch(steerable.then_some(&*steer), || self.turn(text, compact));
        // Lines the model never read return to the prompt.
        let unread = std::mem::take(&mut *steer.lock().unwrap_or_else(|e| e.into_inner()));
        if !unread.is_empty() {
            self.draft = unread.join("\n");
        }
        turn
    }

    fn turn(&mut self, text: &str, compact: bool) -> Result<ExitCode> {
        if self.model.provider == "claude-code" {
            if self.sandbox != SandboxMode::Off && !self.warned_claude_sandbox {
                output::status(
                    "[harn] Claude Code manages its own sandbox. harn's sandbox and network flags apply only to native tools.",
                )?;
                self.warned_claude_sandbox = true;
            }
            if self.opts.mode == Some(true) && !self.warned_claude_freehand {
                output::status(
                    "[harn] Claude Code manages its own runtime. Ignoring freehand mode.",
                )?;
                self.warned_claude_freehand = true;
            }
        }
        let signals = self.signals.clone();
        // From here on Esc and Ctrl-C cancel the turn, during the snapshot too.
        signals.begin();
        let before = (self.interactive && !compact)
            .then(|| undo::snapshot(&self.opts.cwd))
            .flatten();
        let json = self.opts.json;
        let quiet = self.opts.quiet;
        let clear = self.clear;
        let agent = match self.ensure_agent() {
            Ok(agent) => agent,
            Err(e) => {
                signals.end();
                output::failure(&e.to_string(), json, self.session_id())?;
                return Ok(ExitCode::FAILURE);
            }
        };
        let mut output = output::TurnOutput::new(json, quiet, signals.cancel.clone()).clear(clear);
        let result = if compact {
            agent.compact(text, &mut |event| output.event(event))
        } else {
            agent.prompt(text, &mut |event| output.event(event))
        };
        let cancelled = signals.end();
        if let Err(e) = &result {
            if !output.error_seen {
                output.event(AgentEvent::Error(e.to_string()));
            }
            eprintln!("harn: {}", harn::terminal::stderr(&e.to_string()));
        } else if cancelled {
            output.event(AgentEvent::Error("turn cancelled".into()));
            eprintln!("harn: turn cancelled");
        }
        agent.meter.prices.poll(false);
        let _ = agent.collect_helpers();
        let undo = before.and_then(|before| {
            let home = harn::config::harn_home().ok();
            undo::finish(before, home.as_deref())
        });
        let changes = undo.as_ref().and_then(undo::Undo::summary);
        let finished = output.finish(agent, result.is_err() || cancelled, changes);
        let stale_prices = agent.meter.prices.take_failure();
        if self.interactive && !compact {
            self.undo = undo;
        }
        finished?;
        if stale_prices {
            output::status(output::PRICE_NOTE)?;
        }
        Ok(if cancelled && !json {
            ExitCode::from(130)
        } else if result.is_err() || cancelled {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        })
    }
}

/// Read standard input to its end. Next to a prompt it is optional, and some callers
/// leave it open without ever writing to it.
fn read_piped(prompted: bool) -> Result<String> {
    use std::os::{fd::AsFd, unix::fs::FileTypeExt};
    let mut stdin = io::stdin();
    if prompted && !editor::ready(&stdin, 3_000) {
        let file = std::fs::File::from(stdin.as_fd().try_clone_to_owned()?);
        // Agents and editors start commands on a socket. A shell pipe has a program at
        // the other end, which can take its time.
        if file.metadata()?.file_type().is_socket() {
            output::status(
                "[harn] standard input is open but empty; going on without it (add </dev/null to skip this wait)",
            )?;
            return Ok(String::new());
        }
        output::status("[harn] waiting for piped input (add </dev/null when there is none)")?;
    }
    let mut piped = String::new();
    stdin.read_to_string(&mut piped)?;
    Ok(piped)
}

fn hook_status(event: AgentEvent) {
    if let AgentEvent::HookMessage(line) = event {
        let _ = output::status(&line);
    }
}
pub fn run() -> Result<ExitCode> {
    if harn::sandbox::helper()? {
        return Ok(ExitCode::SUCCESS);
    }
    let mut opts = Options::parse()?;
    if opts.help || opts.version {
        let text = if opts.help {
            args::HELP.into()
        } else {
            format!("harn {}", harn::VERSION)
        };
        if opts.json {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    opts.validate()?;
    // Runs started through `$HARN` know their depth and inherit the budget.
    let depth = std::env::var("HARN_DEPTH")
        .ok()
        .and_then(|d| d.parse::<usize>().ok())
        .unwrap_or(0);
    if depth > MAX_DEPTH {
        return Err("helper depth limit reached: a helper's helpers cannot start more".into());
    }
    if opts.account.is_none() && !opts.new_account {
        opts.account = std::env::var("HARN_ACCOUNT").ok().filter(|s| !s.is_empty());
    }
    if opts.max_cost.is_none() {
        opts.max_cost = std::env::var("HARN_MAX_COST")
            .ok()
            .and_then(|n| n.parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0);
    }
    let home = harn::config::harn_home()?;
    tools::bash::cleanup_spools(&home.join("tmp"));
    let command = opts.prompt.first().cloned();
    let command = command.as_deref();
    if matches!(command, Some("login" | "logout" | "models"))
        && opts.prompt.get(1).is_some_and(|s| s == "chatgpt")
    {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        if opts.prompt.len() != 2 {
            return Err("unexpected ChatGPT command arguments".into());
        }
        let store = Store::from_env()?;
        match command.unwrap() {
            "login" => {
                if opts.new_account && opts.account.is_some() {
                    return Err("--new-account conflicts with --account".into());
                }
                auth::login(
                    &store,
                    opts.account.as_deref(),
                    opts.new_account,
                    opts.no_browser,
                )?;
            }
            "logout" => store.logout(opts.account.as_deref())?,
            "models" => {
                for (slug, name) in store.session(opts.account.as_deref())?.models()? {
                    println!("{}", harn::terminal::stdout(&format!("{slug}  {name}")));
                }
            }
            _ => unreachable!(),
        }
        return Ok(ExitCode::SUCCESS);
    }
    if opts.no_browser || opts.new_account {
        return Err("--no-browser and --new-account require harn login chatgpt".into());
    }
    if command == Some("history") {
        opts.history.run(&opts.cwd, &opts.prompt[1..], opts.json)?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("skills") && opts.prompt.len() == 1 {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        list_skills(&opts.cwd, io::stdout().lock())?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("config") {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        let usage = "usage: harn config | harn config set KEY VALUE | harn config unset KEY";
        match &opts.prompt[1..] {
            [] => {
                let path = harn::config::harn_home()?.join("config.json");
                let text = std::fs::read_to_string(&path).unwrap_or_else(|_| "{}\n".into());
                println!("{}", harn::terminal::stdout(&path.display().to_string()));
                print!("{}", harn::terminal::stdout(&text));
                let model = doctor::default_model(&Config::load()?);
                println!(
                    "{}",
                    harn::terminal::stdout(&format!("default model in use: {model}"))
                );
            }
            [verb, key, value] if verb == "set" => {
                let path = Config::edit(key, Some(value))?;
                eprintln!(
                    "Saved {key} in {}",
                    harn::terminal::stderr(&path.display().to_string())
                );
            }
            [verb, key] if verb == "unset" => {
                let path = Config::edit(key, None)?;
                eprintln!(
                    "Removed {key} from {}",
                    harn::terminal::stderr(&path.display().to_string())
                );
            }
            _ => return Err(usage.into()),
        }
        return Ok(ExitCode::SUCCESS);
    }
    let config = Config::load()?;
    if command == Some("key") {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        keys::command(&opts.prompt[1..], &config)?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("notes") && opts.prompt.len() <= 2 {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        notes(
            &opts.cwd,
            opts.prompt.get(1).map_or("", String::as_str),
            false,
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("model") && opts.prompt.len() <= 2 {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        let save = |name: &str| -> Result<()> {
            let model = config.resolve_model(name)?;
            if !models::known(&config, &model.provider) {
                return Err(format!("unknown model provider: {}", model.provider).into());
            }
            Config::edit("default_model", Some(name))?;
            eprintln!(
                "Default model: {}",
                harn::terminal::stderr(&model.to_string())
            );
            Ok(())
        };
        if let Some(name) = opts.prompt.get(1) {
            save(name)?;
            return Ok(ExitCode::SUCCESS);
        }
        let current = doctor::default_model(&config);
        let list = models::available(&config, &current, opts.account.as_deref());
        match picker() {
            Some(mut tty) => {
                let rows: Vec<String> = models::rows(&list)
                    .iter()
                    .map(|r| harn::terminal::stderr(r))
                    .collect();
                if let Some(i) = tty.select("Default model", &rows, Some(0))?
                    && i > 0
                {
                    save(&list[i].0)?;
                }
            }
            None => {
                println!(
                    "{}",
                    harn::terminal::stdout(&format!("default model in use: {current}"))
                );
                for row in models::rows(&list[1..]) {
                    println!("{}", harn::terminal::stdout(&row));
                }
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("usage") {
        return opts
            .usage
            .run(&config, &opts.cwd, &opts.prompt[1..], opts.json);
    }
    if matches!(command, Some("hooks" | "trust")) {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        hooks::command(&config, &opts.cwd, &opts.prompt)?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("sessions") {
        match &opts.prompt[1..] {
            [] => sessions::list(
                &opts.cwd,
                opts.search.as_deref().unwrap_or(""),
                opts.json,
                false,
            )?,
            [rm, id] if rm == "rm" && opts.search.is_none() && !opts.json => sessions::remove(id)?,
            _ => {
                return Err(
                    "usage: harn sessions [--search QUERY] [--json] | harn sessions rm ID".into(),
                );
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if command == Some("mcp") && opts.prompt.len() == 1 {
        mcp::serve(opts, depth)?;
        return Ok(ExitCode::SUCCESS);
    }
    if opts.search.is_some() {
        return Err("--search requires harn sessions".into());
    }
    if command == Some("resume") && opts.prompt.len() <= 2 {
        if opts.json || opts.latest || opts.resume.is_some() || opts.no_session {
            return Err("usage: harn resume [ID]".into());
        }
        match opts.prompt.get(1) {
            Some(id) => opts.resume = Some(id.clone()),
            None if io::stdin().is_terminal() => {
                match sessions::pick(&opts.cwd, None, picker().as_mut())? {
                    Some(session) => opts.resume = Some(session.header.id),
                    None => return Ok(ExitCode::SUCCESS),
                }
            }
            None => return Err("harn resume needs a terminal or a session ID".into()),
        }
        opts.prompt.clear();
        opts.repl = true;
    }
    if command == Some("doctor") && opts.prompt.len() == 1 {
        if opts.json {
            return Err("--json is for conversation output".into());
        }
        let hooks_ok = hooks::doctor(&config, &opts.cwd);
        return Ok(
            if doctor::run(&config, opts.account.as_deref()) && hooks_ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            },
        );
    }
    let repl = opts.repl || (opts.prompt.is_empty() && io::stdin().is_terminal());
    let mut text = opts.prompt.join(" ");
    // Only arguments name a host command. Text from a pipe is always a prompt.
    let builtin = text
        .split_whitespace()
        .next()
        .filter(|name| text.starts_with('/') && harn::customization::is_builtin(name))
        .map(str::to_owned);
    let mut has_piped = false;
    if !repl && !io::stdin().is_terminal() {
        let piped = read_piped(!text.trim().is_empty())?;
        if !piped.trim().is_empty() {
            has_piped = true;
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&piped);
        }
    }
    if text.trim().is_empty() && !repl {
        if opts.json {
            return Err("no prompt provided".into());
        }
        println!("{}", args::HELP);
        return Ok(ExitCode::SUCCESS);
    }
    let mut pending_session = if let Some(id) = &opts.resume {
        Some(Session::open(id)?)
    } else if opts.latest {
        Some(Session::latest_for(&opts.cwd)?.ok_or("no sessions in this directory")?)
    } else {
        None
    };
    if let Some(session) = &mut pending_session {
        session.claim()?;
        // A resumed conversation continues in its original working directory.
        opts.cwd = session.header.cwd.canonicalize()?;
    }
    let model = if let Some(name) = &opts.model {
        config.resolve_model(name)?
    } else if let Some(session) = &pending_session {
        session.load()?.2
    } else {
        config.resolve_model(&doctor::default_model(&config))?
    };
    // Validate the tool list before entering interactive mode.
    if let Some(names) = &opts.tools {
        tools::select(names)?;
    }
    // An explicit flag wins, then the resumed conversation, then env and config.
    opts.freehand = match opts.mode.or(opts.tools.is_some().then_some(false)) {
        Some(mode) => mode,
        None => match pending_session
            .as_ref()
            .map(session_mode)
            .transpose()?
            .flatten()
        {
            Some(mode) => mode,
            None => freehand(
                std::env::var("HARN_MODE")
                    .ok()
                    .or(config.mode.clone())
                    .as_deref()
                    .unwrap_or("freehand"),
            )?,
        },
    };
    if opts.freehand && !opts.tool_list().split(',').any(|t| t.trim() == "bash") {
        return Err("freehand mode requires bash in --tools".into());
    }
    let reasoning = config.resolve_reasoning(opts.reasoning.as_deref())?;
    let sandbox = SandboxMode::resolve(&opts, &config)?;
    let network = !opts.no_network && config.network.unwrap_or(true);
    let signals = Signals::install(repl, repl::use_editor())?;
    mcp::follow_parent(&signals)?;
    let hook_root = harn::hooks::trust::project_root(&opts.cwd)?;
    let hook_source = if pending_session.is_some() {
        "resume"
    } else {
        "startup"
    }
    .into();
    let interactive = repl && !opts.json && io::stdin().is_terminal();
    let mut app = App {
        hook_root,
        hook_source,
        interactive,
        user_hooks_only: false,
        hook_notes: vec![],
        history: config
            .history_enabled()
            .then(|| harn::history::History::new(home)),
        opts,
        config,
        model,
        reasoning,
        warned_claude_freehand: false,
        warned_claude_sandbox: false,
        sandbox,
        network,
        pending_session,
        pending_hooks: None,
        agent: None,
        signals,
        undo: None,
        ask_all: false,
        clear: true,
        depth,
        steer: Default::default(),
        draft: String::new(),
    };
    app.clear = app.config.display.as_deref() != Some("verbose");
    let mut code = ExitCode::SUCCESS;
    let mut keep_reading = true;
    let mut tty = (repl && repl::use_editor())
        .then(|| editor::Tty::new(app.signals.clone()))
        .transpose()?;
    if let Some(name) = builtin.filter(|_| app.model.provider != "claude-code") {
        // /compact hands its text to the model. Others would act on it, as a path for instance.
        if has_piped && name != "/compact" {
            return Err(
                format!("{name} takes no piped text; put its value on the command line").into(),
            );
        }
        let mut failed = false;
        keep_reading = repl::command(&mut app, &text, &mut failed, tty.as_mut())?;
        if failed {
            code = ExitCode::FAILURE;
        }
    } else if !text.trim().is_empty() {
        code = app.watched_turn(tty.as_mut(), &text, false)?;
    }
    if repl
        && keep_reading
        && signals::ended().is_none()
        && !app.agent.as_ref().is_some_and(|a| a.meter.budget_stopped)
    {
        let repl_code = repl::run(&mut app, tty)?;
        if code == ExitCode::SUCCESS {
            code = repl_code;
        }
    }
    if let Some(agent) = &mut app.agent {
        agent.end_hooks(
            if repl { "prompt_input_exit" } else { "other" },
            &mut hook_status,
        );
        // A helper reports its cost, its own helpers' included, to its parent.
        agent.collect_helpers()?;
        agent.meter.report(true);
    }
    // A signal cancelled the turn. It is closed now, so end as the signal asked.
    Ok(signals::ended().map_or(code, ExitCode::from))
}

pub fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            let json = std::env::args_os()
                .skip(1)
                .take_while(|a| a != "--")
                .any(|a| a == "--json");
            let _ = output::failure(&err.to_string(), json, None);
            signals::ended().map_or(ExitCode::FAILURE, ExitCode::from)
        }
    }
}
