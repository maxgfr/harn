mod args;
mod doctor;
mod editor;
mod history;
mod hooks;
mod keys;
mod markdown;
mod models;
mod output;
mod repl;
mod sessions;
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
use std::{
    io::{self, IsTerminal, Read},
    path::Path,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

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

struct Signals {
    cancel: Arc<AtomicBool>,
    active: AtomicBool,
    prompt_interrupts: AtomicUsize,
    last_idle: Mutex<Option<Instant>>,
}

/// A terminal for the full-screen picker, when input and output are styled terminals.
fn picker() -> Option<editor::Tty> {
    (repl::use_editor() && ui::rich())
        .then(|| editor::Tty::new(Signals::detached()).ok())
        .flatten()
}

impl Signals {
    /// Signals with no handler, for pickers whose raw mode reads Ctrl-C as a key.
    fn detached() -> Arc<Self> {
        Arc::new(Self {
            cancel: Arc::new(AtomicBool::new(false)),
            active: AtomicBool::new(false),
            prompt_interrupts: AtomicUsize::new(0),
            last_idle: Mutex::new(None),
        })
    }

    fn install(interactive: bool, editor: bool) -> Result<Arc<Self>> {
        let signals = Self::detached();
        let handle = signals.clone();
        ctrlc::set_handler(move || {
            if !interactive || handle.active.load(Ordering::SeqCst) {
                handle.cancel.store(true, Ordering::SeqCst);
            } else if editor {
                handle.prompt_interrupts.fetch_add(1, Ordering::SeqCst);
            } else {
                let mut last = handle.last_idle.lock().unwrap();
                if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    std::process::exit(130);
                }
                *last = Some(Instant::now());
                handle.prompt_interrupts.fetch_add(1, Ordering::SeqCst);
                eprint!("\n› ");
            }
        })?;
        Ok(signals)
    }

    fn begin(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        *self.last_idle.lock().unwrap() = None;
        self.active.store(true, Ordering::SeqCst);
    }

    fn end(&self) -> bool {
        self.active.store(false, Ordering::SeqCst);
        self.cancel.swap(false, Ordering::SeqCst)
    }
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
    warned_claude_reasoning: bool,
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
}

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
            agent.history = self.history.clone();
            agent.max_turns = self.opts.max_turns;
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
            self.agent = Some(agent);
        }
        let agent = self.agent.as_mut().unwrap();
        if let Some(set) = self.pending_hooks.take() {
            agent.hooks = set;
        }
        let priced = self.opts.freehand
            || !self.opts.quiet
            || self.opts.json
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
        if let Some(mode) = session_mode(&session)? {
            self.opts.freehand = mode;
        }
        if let Some(agent) = &mut self.agent {
            agent.end_hooks("other", &mut hook_status);
        }
        self.hook_source = "resume".into();
        self.agent = None;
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

    fn switch_model(&mut self, name: &str) -> Result<()> {
        let model = self.config.resolve_model(name)?;
        if let Some(agent) = &mut self.agent {
            let backend = make_backend(&model, &self.config, &self.opts)?;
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
            if let Some(n) = self.opts.max_tokens.or(self.config.max_tokens) {
                agent.max_tokens = n.get();
            }
        } else if let Some(session) = &self.pending_session
            && session.load()?.2 != model
        {
            session.append_model_change(&model)?;
        }
        self.model = model;
        eprintln!("Model: {}", harn::terminal::stderr(&self.model.to_string()));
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

    fn new_session(&mut self) -> Result<()> {
        let session = if self.opts.no_session {
            None
        } else {
            Some(Session::create(&self.opts.cwd, &self.model)?)
        };
        if let Some(agent) = &mut self.agent {
            agent.end_hooks("clear", &mut hook_status);
        }
        self.hook_source = "clear".into();
        self.agent = None;
        self.pending_session = session;
        eprintln!("New conversation");
        Ok(())
    }

    fn turn(&mut self, text: &str, compact: bool) -> Result<ExitCode> {
        if self.model.provider == "claude-code" {
            if self.reasoning.is_some() && !self.warned_claude_reasoning {
                eprintln!(
                    "Note: Claude Code manages its own thinking; ignoring harn's reasoning setting."
                );
                self.warned_claude_reasoning = true;
            }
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
        let before = (self.interactive && !compact)
            .then(|| undo::snapshot(&self.opts.cwd))
            .flatten();
        let json = self.opts.json;
        let quiet = self.opts.quiet;
        let signals = self.signals.clone();
        signals.begin();
        let agent = match self.ensure_agent() {
            Ok(agent) => agent,
            Err(e) => {
                signals.end();
                output::failure(&e.to_string(), json, self.session_id())?;
                return Ok(ExitCode::FAILURE);
            }
        };
        let mut output = output::TurnOutput::new(json, quiet, signals.cancel.clone());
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
        output.finish(agent, result.is_err() || cancelled)?;
        if agent.meter.prices.take_failure() {
            output::status(output::PRICE_NOTE)?;
        }
        if let Some(before) = before {
            self.undo = undo::finish(before);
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
        let custom: Vec<String> = config.providers.keys().cloned().collect();
        keys::command(&opts.prompt[1..], &custom)?;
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
        opts.usage
            .run(&config, &opts.cwd, &opts.prompt[1..], opts.json)?;
        return Ok(ExitCode::SUCCESS);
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
    if !repl && !io::stdin().is_terminal() {
        let mut piped = String::new();
        io::stdin().read_to_string(&mut piped)?;
        if !piped.trim().is_empty() {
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
        warned_claude_reasoning: false,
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
    };
    let mut code = ExitCode::SUCCESS;
    let mut keep_reading = true;
    if text.starts_with('/')
        && app.model.provider != "claude-code"
        && text
            .split_whitespace()
            .next()
            .is_some_and(harn::customization::is_builtin)
    {
        let mut failed = false;
        keep_reading = repl::command(&mut app, &text, &mut failed, None)?;
        if failed {
            code = ExitCode::FAILURE;
        }
    } else if !text.trim().is_empty() {
        code = app.turn(&text, false)?;
    }
    if repl && keep_reading && !app.agent.as_ref().is_some_and(|a| a.meter.budget_stopped) {
        let repl_code = repl::run(&mut app)?;
        if code == ExitCode::SUCCESS {
            code = repl_code;
        }
    }
    if let Some(agent) = &mut app.agent {
        agent.end_hooks(
            if repl { "prompt_input_exit" } else { "other" },
            &mut hook_status,
        );
    }
    Ok(code)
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
            ExitCode::FAILURE
        }
    }
}
