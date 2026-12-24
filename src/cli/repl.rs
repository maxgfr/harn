use super::{
    App,
    args::Result,
    editor::{Files, Input, Prompt, Tty},
    history, models, sessions,
};
use harn::auth::{self, Store};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    process::ExitCode,
    sync::atomic::Ordering,
};

const HELP: &str = "Conversation
  /new                   Start a fresh conversation
  /clear                 Clear the screen and start a fresh conversation
  /sessions [QUERY]      List conversations for this directory
  /resume [ID]           Pick a recent conversation (or open ID) and continue it
  /rename TITLE          Name the current conversation
  /export [PATH]         Write the conversation as Markdown (default harn-ID.md)
  /compact [focus]       Summarize earlier context without tools
  /history [QUERY]       List recent prompts in this directory
Model
  /model [PROVIDER/MODEL] Switch models; without a name, pick from usable models
  /models                List models usable on this machine
  /reasoning LEVEL       Set reasoning (none|minimal|low|medium|high|xhigh|max)
  /mode freehand|tools   Select the native runtime mode (freehand: one bash tool)
  /login chatgpt         Sign in to ChatGPT
Project
  /notes [rm]            Show (or delete) the notes the model keeps for this project
  /undo                  Restore files changed by the last turn (git repositories)
  /diff                  Show what the last turn changed (git repositories)
  !COMMAND               Run a shell command yourself; the model reads it with the next prompt
  /skills                List skills, scopes and paths (invoke with /name [args])
  /tools                 Show selected tools
Display
  /verbose               Toggle between the clear display and every tool call
  /help                  Show commands
  /quit                  Exit (or Ctrl-D)
Keys
  Alt+Enter, Ctrl-J or \\ at the end adds a line (Shift+Enter where the terminal sends it).
  Up/Down move between lines, then recall prompts. Ctrl-R searches (Enter accepts, Esc cancels).
  Left/Right move, with Alt or Ctrl by word. Home/End or Ctrl-A/E move to either end of the line.
  Ctrl-U/K erase to the start/end, Ctrl-W erases the previous word. Paste preserves newlines.
  / lists commands and @ project files: Up/Down choose, Tab inserts, Enter runs or inserts, Esc closes.
  Shift+Tab switches approvals between auto (the model decides) and ask.
  @path.png (or .jpg, .gif, .webp) attaches an image; other files are named, not attached.
  During a turn, type and press Enter to steer the model; Esc or Ctrl-C cancels the turn.
  Ctrl-C clears input; twice within two seconds at the prompt exits.";

pub(super) fn command(
    app: &mut App,
    text: &str,
    failed: &mut bool,
    tty: Option<&mut Tty>,
) -> Result<bool> {
    // Full-screen pickers need the interactive editor and styled output.
    let picker = tty.filter(|_| super::ui::rich());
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
        "/model" => match picker {
            Some(tty) => {
                let current = app.model.to_string();
                let list = models::available(&app.config, &current, app.opts.account.as_deref());
                let rows: Vec<String> = models::rows(&list)
                    .iter()
                    .map(|r| harn::terminal::stderr(r))
                    .collect();
                if let Some(i) = tty.select("Switch model", &rows, Some(0))?
                    && i > 0
                {
                    app.switch_model(&list[i].0)?;
                }
                eprintln!("Model: {}", harn::terminal::stderr(&app.model.to_string()));
            }
            None => eprintln!(
                "Model: {} (use /model PROVIDER/MODEL to switch)",
                harn::terminal::stderr(&app.model.to_string())
            ),
        },
        "/reasoning" if !arg.is_empty() => app.set_reasoning(arg)?,
        "/reasoning" => eprintln!("Reasoning: {}", app.reasoning.as_deref().unwrap_or("unset")),
        "/models" => {
            let current = app.model.to_string();
            let list = models::available(&app.config, &current, app.opts.account.as_deref());
            for row in models::rows(&list) {
                eprintln!("{}", harn::terminal::stderr(&row));
            }
            eprintln!(
                "Any provider/model works with /model, for example openrouter/VENDOR/MODEL or lmstudio/MODEL."
            );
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
        "/clear" => {
            // Off a terminal there is nothing to clear: same as /new.
            if picker.is_some() {
                eprint!("\x1b[H\x1b[2J\x1b[3J");
            }
            app.new_session()?;
            if super::ui::rich() && use_editor() {
                welcome(app);
            }
        }
        "/verbose" => {
            app.clear = !app.clear;
            eprintln!(
                "Display: {}",
                if app.clear {
                    "clear (tool calls run behind the spinner)"
                } else {
                    "verbose (every tool call and turn meter)"
                }
            );
        }
        "/notes" => super::notes(&app.opts.cwd, arg)?,
        "/skills" => super::list_skills(&app.opts.cwd, io::stderr().lock())?,
        "/sessions" => sessions::list(&app.opts.cwd, arg, false, true)?,
        "/resume" if app.opts.no_session => {
            return Err(
                "--no-session conflicts with /resume: it would record this conversation".into(),
            );
        }
        "/resume" => {
            let picked = if arg.is_empty() {
                sessions::pick(&app.opts.cwd, app.session_id(), picker)?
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
                .as_mut()
                .ok_or("nothing to undo (needs a git repository)")?;
            if undo.is_empty() {
                return Err("the last turn changed no files".into());
            }
            let report = undo.apply()?;
            let show = |verb: &str, path: &std::path::Path, why: &str| {
                let line = format!("{verb} {}{why}", path.display());
                eprintln!("{}", harn::terminal::stderr(&line));
            };
            for path in &report.removed {
                show("removed", path, "");
            }
            for path in &report.restored {
                show("restored", path, "");
            }
            for (path, why) in &report.left {
                show("not reverted:", path, &format!(" ({why})"));
            }
            let left = report.left.len();
            let done = report.removed.len() + report.restored.len();
            if left == 0 {
                app.undo = None;
                eprintln!(
                    "{}",
                    if done > 0 {
                        "Restored files changed by the last turn"
                    } else {
                        "Files are already as they were before the last turn"
                    }
                );
            }
            if let Some(agent) = &mut app.agent
                && (left == 0 || done > 0)
            {
                let mut note =
                    "The user ran /undo: harn reverted the file changes of the previous turn."
                        .to_string();
                if left > 0 {
                    let kept: Vec<_> = report
                        .left
                        .iter()
                        .map(|(path, _)| path.display().to_string())
                        .collect();
                    note.push_str(&format!(
                        " These paths stayed as they were: {}",
                        kept.join(", ")
                    ));
                }
                agent.note(&note)?;
            }
            if left > 0 {
                return Err(format!(
                    "{left} of {} changed files not reverted; fix the cause and run /undo again",
                    left + done
                )
                .into());
            }
        }
        "/diff" => {
            let undo = app
                .undo
                .as_ref()
                .filter(|undo| !undo.is_empty())
                .ok_or("no file changes from the last turn (needs a git repository)")?;
            let (text, cut) = undo.diff()?;
            eprint!("{}", super::ui::diff(&text, cut, super::ui::rich()));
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

/// The working directory with the home directory shortened to `~`.
fn short_cwd(app: &App) -> String {
    let cwd = app.opts.cwd.display().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && cwd.starts_with(&home) => {
            format!("~{}", &cwd[home.len()..])
        }
        _ => cwd,
    }
}

fn git(cwd: &std::path::Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn compact(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Status lines under the prompt: route and work tree, usage, approval mode.
fn status_lines(app: &App) -> Vec<String> {
    let mut route = vec![app.model.to_string()];
    route.extend(app.reasoning.clone());
    route.push(
        (if app.opts.freehand {
            "freehand"
        } else {
            "tools"
        })
        .into(),
    );
    route.push(short_cwd(app));
    if let Some(branch) = git(&app.opts.cwd, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        let stat = git(&app.opts.cwd, &["diff", "--shortstat", "HEAD"]).unwrap_or_default();
        let count = |word: &str| {
            stat.split(", ")
                .find(|part| part.contains(word))
                .and_then(|part| part.split_whitespace().next()?.parse::<u64>().ok())
                .unwrap_or(0)
        };
        route.push(format!(
            "⎇ {branch} (+{},-{})",
            count("insertion"),
            count("deletion")
        ));
    }
    let mut lines = vec![route.join(" · ")];
    if let Some(agent) = &app.agent {
        let (usage, last, window) = agent.meter.context(&agent.model);
        if usage.total_input() > 0 {
            let mut parts = Vec::new();
            if let Some(window) = window.filter(|w| *w > 0) {
                parts.push(format!("ctx {:.0}%", 100.0 * last as f64 / window as f64));
            }
            parts.push(format!("in {}", compact(usage.total_input())));
            parts.push(format!("out {}", compact(usage.output)));
            parts.push(format!("cache {:.0}%", usage.cache_percent()));
            if let Some(cost) = agent.meter.session_cost() {
                let digits = if cost < 1.0 { 4 } else { 2 };
                parts.push(format!("session ≈${cost:.digits$}"));
            }
            lines.push(parts.join(" · "));
        }
    }
    lines.push(
        if app.model.provider == "claude-code" {
            "⏵⏵ the claude CLI handles approvals"
        } else if app.ask_all {
            "⏵⏵ ask: approve each tool call (shift+tab to switch)"
        } else {
            "⏵⏵ auto: the model decides (shift+tab to switch)"
        }
        .to_string()
            + if app.clear { "" } else { " · verbose" },
    );
    lines.iter().map(|l| harn::terminal::stderr(l)).collect()
}

fn welcome(app: &App) {
    // The status lines under the prompt show the model and the directory.
    let resumed = match app.session_id() {
        Some(id) => format!(" · resumed {}", harn::terminal::stderr(id)),
        None => String::new(),
    };
    eprintln!(
        "\x1b[1mharn\x1b[0m {}\x1b[2m{resumed}\x1b[0m",
        harn::VERSION
    );
    eprintln!("\x1b[2m/help commands · /resume past conversations · ctrl-d exits\x1b[0m\n");
}

/// What `/help` says about a built-in command: its text starts at a fixed column.
fn about(name: &str) -> &'static str {
    HELP.lines()
        .find(|line| {
            line.strip_prefix("  ")
                .and_then(|line| line.strip_prefix(name))
                .is_some_and(|rest| rest.starts_with(' '))
        })
        .and_then(|line| line.get(25..))
        .unwrap_or("")
}

/// Slash commands with their descriptions, in the order that wins a name: built-ins,
/// loaded custom commands, skills.
fn completions(app: &App) -> (Vec<String>, Vec<String>) {
    let mut all: Vec<(String, String)> = harn::customization::BUILTINS
        .iter()
        .map(|name| (name.to_string(), about(name).to_owned()))
        .collect();
    let hooks = app.agent.as_ref().map(|a| &a.hooks);
    let mut add = |name: &str, about: &str| {
        let clean = harn::terminal::Filter::default().push(about);
        let about = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        all.push((name.to_owned(), about));
    };
    if let Some(set) = hooks.or(app.pending_hooks.as_ref()) {
        for (name, about) in set.customization.descriptions() {
            add(name, about);
        }
    }
    for skill in harn::context::skills(&app.opts.cwd) {
        add(&format!("/{}", skill.name), &skill.description);
    }
    // A stable sort keeps the entry that wins a name first.
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all.dedup_by(|a, b| a.0 == b.0);
    all.into_iter().unzip()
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
    let rich = tty.is_some() && super::ui::rich();
    let mut draft = String::new();
    loop {
        if app.agent.as_ref().is_some_and(|a| a.meter.budget_stopped) {
            break;
        }
        let text = if let Some(tty) = &mut tty {
            let (commands, about) = completions(app);
            let prompt = Prompt {
                history: match &app.history {
                    Some(store) => store.recall(&app.opts.cwd)?,
                    None => Vec::new(),
                },
                commands,
                about,
                files: Files::new(app.opts.cwd.clone()),
                footer: if rich { status_lines(app) } else { Vec::new() },
                text: std::mem::take(&mut draft),
                rich,
            };
            match tty.prompt(prompt)? {
                Input::Submit(text) => text,
                Input::Cycle(text) => {
                    app.ask_all = !app.ask_all;
                    if let Some(agent) = &mut app.agent {
                        agent.ask_all = app.ask_all;
                    }
                    draft = text;
                    continue;
                }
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
        // A command for the shell, only in the editor: piped prompts stay prompts.
        let shell = text.strip_prefix('!').filter(|_| !app.opts.json);
        if let (Some(shell), Some(tty)) = (shell, &mut tty) {
            if !shell.trim().is_empty()
                && let Err(e) = tty.watch(None, || app.shell(shell.trim()))
            {
                eprintln!("harn: {}", harn::terminal::stderr(&e.to_string()));
                failed = true;
            }
        } else if text.starts_with('/') {
            match command(app, &text, &mut failed, tty.as_mut()) {
                Ok(false) => break,
                Ok(true) => {}
                Err(e) => {
                    eprintln!("harn: {}", harn::terminal::stderr(&e.to_string()));
                    failed = true;
                }
            }
        } else {
            let steer = app.steer.clone();
            let steerable = app
                .agent
                .as_ref()
                .map_or(app.model.provider != "claude-code", |a| a.steerable());
            let turn = match &mut tty {
                Some(tty) => tty.watch(steerable.then_some(&*steer), || app.turn(&text, false)),
                None => app.turn(&text, false),
            };
            // Lines the model never read return to the prompt.
            let unread = std::mem::take(&mut *steer.lock().unwrap_or_else(|e| e.into_inner()));
            if !unread.is_empty() {
                draft = unread.join(" ");
            }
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
