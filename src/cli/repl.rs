use super::{
    App,
    args::Result,
    editor::{Input, Tty},
    history, sessions,
};
use harn::auth::{self, Store};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    process::ExitCode,
    sync::atomic::Ordering,
};

const HELP: &str = "/model PROVIDER/MODEL  Switch models (aliases also work)
/reasoning LEVEL       Set reasoning (none|minimal|low|medium|high|xhigh|max)
/mode freehand|tools   Select the native runtime mode (freehand: one bash tool)
/models                List available provider routes
/login chatgpt         Sign in to ChatGPT
/new                   Start a fresh conversation
/skills                List skills, scopes and paths (invoke with /name [args])
/sessions [QUERY]      List conversations for this directory
/resume [ID]           Pick a recent conversation (or open ID) and continue it
/rename TITLE          Name the current conversation
/export [PATH]         Write the conversation as Markdown (default harn-ID.md)
/history [QUERY]       List recent prompts in this directory
/compact [focus]       Summarize earlier context without tools
/undo                  Restore files changed by the last turn (git repositories)
/tools                 Show selected tools
/help                  Show commands
/quit                  Exit (or Ctrl-D)
End a line with \\ to continue onto the next line.
Up/Down recall prompts. Ctrl-R searches (Enter accepts, Esc or Ctrl-G cancels).
Left/Right move. Home/End or Ctrl-A/E move to either end. Backspace/Delete erase.
Ctrl-U/K erase to the start/end, Ctrl-W erases the previous word. Paste preserves newlines.
Tab completes slash commands. @path.png (or .jpg, .gif, .webp) attaches an image.
Esc or Ctrl-C cancels a running turn. Ctrl-C clears input; twice within two seconds at the prompt exits.";

pub(super) fn command(app: &mut App, text: &str, failed: &mut bool) -> Result<bool> {
    let (name, arg) = text
        .split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((text, ""));
    match name {
        "/quit" => return Ok(false),
        "/help" => {
            eprintln!("{HELP}");
            let skills = harn::context::skills(&app.opts.cwd);
            let custom = if app.model.provider == "claude-code" {
                None
            } else {
                Some(&app.native_hooks()?.customization)
            };
            for s in skills {
                let name = format!("/{}", s.name);
                let shadow = if harn::customization::is_builtin(&name) {
                    " (shadowed by built-in)".into()
                } else if custom.is_some_and(|c| c.contains(&name)) {
                    " (shadowed by custom command)".into()
                } else if let Some(path) = s.shadowed_by {
                    format!(" (shadowed by {})", path.display())
                } else {
                    String::new()
                };
                // One line per skill; harn skills prints the full descriptions.
                let mut about: String = s.description.chars().take(72).collect();
                if s.description.chars().count() > 72 {
                    about.push('…');
                }
                eprintln!(
                    "{}",
                    harn::terminal::Filter::default()
                        .push(&format!("{name}  {about} [skill]{shadow}"))
                );
            }
            if let Some(commands) = custom {
                for line in commands.help() {
                    eprintln!("{}", harn::terminal::Filter::default().push(&line));
                }
            }
        }
        "/mode" => {
            if arg.is_empty() {
                let mode = if app.opts.freehand {
                    "freehand"
                } else {
                    "tools"
                };
                eprintln!("Mode: {mode} (use /mode freehand|tools to switch)");
            } else {
                let freehand = super::freehand(arg)?;
                if freehand && !app.opts.tool_list().split(',').any(|t| t.trim() == "bash") {
                    return Err("freehand mode requires bash in --tools".into());
                }
                app.opts.freehand = freehand;
                eprintln!("Mode: {}", if freehand { "freehand" } else { "tools" });
            }
        }
        "/model" if !arg.is_empty() => app.switch_model(arg)?,
        "/model" => eprintln!(
            "Model: {} (use /model PROVIDER/MODEL to switch)",
            harn::terminal::stderr(&app.model.to_string())
        ),
        "/reasoning" if !arg.is_empty() => app.set_reasoning(arg)?,
        "/reasoning" => eprintln!("Reasoning: {}", app.reasoning.as_deref().unwrap_or("unset")),
        "/models" => {
            eprintln!(
                "Providers: anthropic, openai, openrouter, chatgpt, claude-code, zai, deepseek, kimi, qwen, minimax, ollama, lmstudio"
            );
            for name in app.config.providers.keys() {
                eprintln!("{}", harn::terminal::stderr(name));
            }
            for (name, model) in &app.config.aliases {
                eprintln!("{}", harn::terminal::stderr(&format!("  {name} → {model}")));
            }
            eprintln!("Run harn models chatgpt to list models available to your plan.");
        }
        "/login" if arg == "chatgpt" => {
            auth::login(
                &Store::from_env()?,
                app.opts.account.as_deref(),
                false,
                false,
            )?;
            if app.model.provider == "chatgpt" && app.agent.is_some() {
                let model = app.model.to_string();
                app.switch_model(&model)?;
            }
        }
        "/new" => app.new_session()?,
        "/skills" => super::list_skills(&app.opts.cwd, io::stderr().lock())?,
        "/sessions" => sessions::list(&app.opts.cwd, arg, false, true)?,
        "/resume" => {
            let picked = if arg.is_empty() {
                sessions::pick(&app.opts.cwd, app.session_id())?
            } else {
                Some(harn::session::Session::open(arg)?)
            };
            if let Some(session) = picked {
                app.resume_session(session)?;
            }
        }
        "/rename" | "/export" => {
            let Some(session) = app.session() else {
                return Err("no conversation yet; send a prompt first".into());
            };
            if name == "/export" {
                let path = sessions::export(session, &app.opts.cwd, arg)?;
                eprintln!(
                    "Exported {}",
                    harn::terminal::stderr(&path.display().to_string())
                );
            } else if arg.is_empty() {
                return Err("usage: /rename TITLE".into());
            } else {
                session.set_title(arg)?;
                eprintln!("Renamed conversation");
            }
        }
        "/history" => history::Options::default().list(
            &harn::history::History::new(harn::config::harn_home()?),
            &app.opts.cwd,
            arg,
            false,
            io::stderr().lock(),
        )?,
        "/undo" => {
            let undo = app
                .undo
                .as_ref()
                .ok_or("nothing to undo (needs a git repository)")?;
            if undo.is_empty() {
                return Err("the last turn changed no files".into());
            }
            for path in undo.apply()? {
                eprintln!("removed {}", harn::terminal::stderr(&path));
            }
            app.undo = None;
            eprintln!("Restored files changed by the last turn");
            if let Some(agent) = &mut app.agent {
                agent.note(
                    "The user ran /undo: harn reverted the file changes of the previous turn.",
                )?;
            }
        }
        "/compact" => {
            *failed |= app.turn(arg, true)? != ExitCode::SUCCESS;
        }
        "/tools" => {
            let list = if app.opts.freehand && app.model.provider != "claude-code" {
                "bash"
            } else {
                app.opts.tool_list()
            };
            let names = list
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(", ");
            eprintln!(
                "Tools: {}",
                if names.is_empty() { "(none)" } else { &names }
            );
            if app.model.provider == "claude-code" {
                eprintln!("Claude Code manages its own tools.");
            }
        }
        _ if (app.model.provider != "claude-code"
            && app.native_hooks()?.customization.contains(name))
            || harn::context::skills(&app.opts.cwd)
                .iter()
                .any(|s| name.strip_prefix('/') == Some(&s.name)) =>
        {
            *failed |= app.turn(text, false)? != ExitCode::SUCCESS;
        }
        _ => return Err("Unknown command. Type /help for commands.".into()),
    }
    Ok(true)
}

pub(super) fn use_editor() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

fn plain_prompt(app: &App, interrupts: &mut usize, failed: &mut bool) -> Result<Option<String>> {
    let mut pending = String::new();
    loop {
        eprint!("{}", if pending.is_empty() { "› " } else { "… " });
        io::stderr().flush()?;
        let mut line = String::new();
        // Lock per line so commands such as /resume can read their own answer.
        let n = match io::stdin().lock().read_line(&mut line) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                pending.clear();
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let now = app.signals.prompt_interrupts.load(Ordering::SeqCst);
        if now != *interrupts {
            pending.clear();
            *interrupts = now;
        }
        if n == 0 {
            if !pending.is_empty() {
                eprintln!("harn: incomplete multiline prompt at end of input");
                *failed = true;
            }
            return Ok(None);
        }
        *app.signals.last_idle.lock().unwrap() = None;
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(part) = line.strip_suffix('\\') {
            pending.push_str(part);
            pending.push('\n');
            continue;
        }
        pending.push_str(line);
        return Ok(Some(pending));
    }
}

fn welcome(app: &App) {
    let cwd = app.opts.cwd.display().to_string();
    let cwd = match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && cwd.starts_with(&home) => {
            format!("~{}", &cwd[home.len()..])
        }
        _ => cwd,
    };
    let reasoning = app
        .reasoning
        .as_deref()
        .map(|r| format!(" · {r}"))
        .unwrap_or_default();
    let resumed = match app.session_id() {
        Some(id) => format!(" · resumed {id}"),
        None => String::new(),
    };
    let line = format!("{}{reasoning} · {cwd}{resumed}", app.model);
    eprintln!(
        "\x1b[1mharn\x1b[0m {} \x1b[2m{}\x1b[0m",
        harn::VERSION,
        harn::terminal::stderr(&line)
    );
    eprintln!("\x1b[2m/help commands · /resume past conversations · ctrl-d exits\x1b[0m\n");
}

/// Slash commands for Tab: built-ins, loaded custom commands and skills.
fn completions(app: &App) -> Vec<String> {
    let mut names: Vec<String> = harn::customization::BUILTINS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let hooks = app.agent.as_ref().map(|a| &a.hooks);
    if let Some(set) = hooks.or(app.pending_hooks.as_ref()) {
        names.extend(set.customization.names().map(String::from));
    }
    names.extend(
        harn::context::skills(&app.opts.cwd)
            .into_iter()
            .map(|s| format!("/{}", s.name)),
    );
    names.sort();
    names.dedup();
    names
}

pub fn run(app: &mut App) -> Result<ExitCode> {
    let mut tty = use_editor()
        .then(|| Tty::new(app.signals.clone()))
        .transpose()?;
    if tty.is_some() && super::ui::rich() {
        welcome(app);
    }
    let mut failed = false;
    let mut interrupts = app.signals.prompt_interrupts.load(Ordering::SeqCst);
    loop {
        if app.agent.as_ref().is_some_and(|a| a.meter.budget_stopped) {
            break;
        }
        let text = if let Some(tty) = &mut tty {
            let history = match &app.history {
                Some(store) => store.recall(&app.opts.cwd)?,
                None => Vec::new(),
            };
            match tty.prompt(history, completions(app))? {
                Input::Submit(text) => text,
                Input::Eof => break,
                Input::Interrupted => return Ok(ExitCode::from(130)),
            }
        } else if let Some(text) = plain_prompt(app, &mut interrupts, &mut failed)? {
            text
        } else {
            break;
        };
        if text.trim().is_empty() {
            continue;
        }
        if text.starts_with('/') {
            match command(app, &text, &mut failed) {
                Ok(false) => break,
                Ok(true) => {}
                Err(e) => {
                    eprintln!("harn: {}", harn::terminal::stderr(&e.to_string()));
                    failed = true;
                }
            }
        } else {
            let turn = match &mut tty {
                Some(tty) => tty.watch(|| app.turn(&text, false)),
                None => app.turn(&text, false),
            };
            match turn {
                Ok(code) => failed |= code != ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("harn: {}", harn::terminal::stderr(&e.to_string()));
                    failed = true;
                }
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
