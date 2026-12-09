use super::{App, args::Result, list_sessions};
use harn::{
    auth::{self, Store},
    tools,
};
use std::{
    io::{self, BufRead, Write},
    process::ExitCode,
    sync::atomic::Ordering,
};

const HELP: &str = "/model PROVIDER/MODEL  Switch models (aliases also work)
/reasoning LEVEL       Set reasoning (none|minimal|low|medium|high|xhigh)
/models                List available provider routes
/login chatgpt         Sign in to ChatGPT
/new                   Start a fresh conversation
/sessions              List sessions for this directory
/compact [focus]       Summarize earlier context without tools
/tools                 Show selected tools
/help                  Show commands
/quit                  Exit (or Ctrl-D)
End a line with \\ to continue onto the next line.
Ctrl-C cancels a turn; twice within two seconds at the prompt exits.";

fn command(app: &mut App, text: &str, failed: &mut bool) -> Result<bool> {
    let (name, arg) = text
        .split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((text, ""));
    match name {
        "/quit" => return Ok(false),
        "/help" => eprintln!("{HELP}"),
        "/model" if !arg.is_empty() => app.switch_model(arg)?,
        "/model" => eprintln!("Model: {} (use /model PROVIDER/MODEL to switch)", app.model),
        "/reasoning" if !arg.is_empty() => app.set_reasoning(arg)?,
        "/reasoning" => eprintln!("Reasoning: {}", app.reasoning.as_deref().unwrap_or("unset")),
        "/models" => {
            eprintln!(
                "Providers: anthropic, openai, openrouter, chatgpt, claude-code, ollama, lmstudio"
            );
            for name in app.config.providers.keys() {
                eprintln!("  {name}");
            }
            for (name, model) in &app.config.aliases {
                eprintln!("  {name} → {model}");
            }
            eprintln!("Run harn models chatgpt to list models available to your plan.");
        }
        "/login" if arg == "chatgpt" => {
            auth::login(&Store::default(), app.opts.account.as_deref(), false, false)?;
            if app.model.provider == "chatgpt" && app.agent.is_some() {
                let model = app.model.to_string();
                app.switch_model(&model)?;
            }
        }
        "/new" => app.new_session()?,
        "/sessions" => list_sessions(&app.opts.cwd, true)?,
        "/compact" => {
            *failed |= app.turn(arg, true)? != ExitCode::SUCCESS;
        }
        "/tools" => {
            let selected = match &app.opts.tools {
                Some(s) => tools::select(s)?,
                None => tools::default_tools(),
            };
            let names: Vec<_> = selected.iter().map(|t| t.spec().name).collect();
            eprintln!(
                "Tools: {}",
                if names.is_empty() {
                    "(none)".into()
                } else {
                    names.join(", ")
                }
            );
            if app.model.provider == "claude-code" {
                eprintln!("Claude Code manages its own tools.");
            }
        }
        _ => eprintln!("Unknown command. Type /help for commands."),
    }
    Ok(true)
}

pub fn run(app: &mut App) -> Result<ExitCode> {
    let mut stdin = io::stdin().lock();
    let mut pending = String::new();
    let mut failed = false;
    let mut interrupts = app.signals.prompt_interrupts.load(Ordering::SeqCst);
    loop {
        eprint!("{}", if pending.is_empty() { "› " } else { "… " });
        io::stderr().flush()?;
        let mut line = String::new();
        let n = match stdin.read_line(&mut line) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                pending.clear();
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let now = app.signals.prompt_interrupts.load(Ordering::SeqCst);
        if now != interrupts {
            pending.clear();
            interrupts = now;
        }
        if n == 0 {
            break;
        }
        *app.signals.last_idle.lock().unwrap() = None;
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(part) = line.strip_suffix('\\') {
            pending.push_str(part);
            pending.push('\n');
            continue;
        }
        pending.push_str(line);
        let text = std::mem::take(&mut pending);
        if text.trim().is_empty() {
            continue;
        }
        if text.starts_with('/') {
            match command(app, text.trim(), &mut failed) {
                Ok(false) => break,
                Ok(true) => {}
                Err(e) => eprintln!("harn: {e}"),
            }
        } else {
            match app.turn(&text, false) {
                Ok(code) => failed |= code != ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("harn: {e}");
                    failed = true;
                }
            }
        }
    }
    Ok(if app.opts.json && failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
