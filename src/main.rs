use harn::{
    agent::{Agent, AgentEvent},
    auth::{self, Store},
    backend::{Backend, claude_code::ClaudeCode},
    config::Config,
    message::{Block, Role},
    provider::{Event, ModelRef, from_model_ref_with_account},
    tools,
};
use lexopt::prelude::*;
use std::{
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    process::ExitCode,
    sync::atomic::Ordering,
};

const HELP: &str = "Usage: harn [OPTIONS] [PROMPT...]
       harn login chatgpt [--account EMAIL] [--new-account] [--no-browser]
       harn logout chatgpt [--account EMAIL]
       harn models chatgpt [--account EMAIL]

Options:
  -m, --model PROVIDER/MODEL  Model (config default or anthropic/claude-sonnet-5-5)
      --tools LIST            Comma-separated tools (default: read,write,edit,bash)
      --max-turns N           Maximum model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
      --account EMAIL         Select a saved ChatGPT email or account label
      --claude-permission-mode MODE  Claude CLI permission mode (default: acceptEdits)
      --claude-strip-api-key  Remove ANTHROPIC_API_KEY from the Claude child environment
  -q, --quiet                 Print final assistant text only
  -h, --help                  Print help
  -V, --version               Print version

Reads prompt text from stdin when piped. Ctrl-C cancels; press again to exit.";

fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut parser = lexopt::Parser::from_env();
    let mut model = None;
    let mut selected = None;
    let mut max_turns = 100;
    let mut cwd = std::env::current_dir()?;
    let mut quiet = false;
    let mut account = None;
    let mut no_browser = false;
    let mut new_account = false;
    let mut permission_mode = None;
    let mut strip_api_key = false;
    let mut prompt = Vec::new();
    while let Some(arg) = parser.next()? {
        match arg {
            Long("help") | Short('h') => {
                println!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            Long("version") | Short('V') => {
                println!("harn {}", harn::VERSION);
                return Ok(ExitCode::SUCCESS);
            }
            Long("model") | Short('m') => model = Some(parser.value()?.string()?),
            Long("tools") => selected = Some(parser.value()?.string()?),
            Long("max-turns") => max_turns = parser.value()?.parse()?,
            Long("cwd") => cwd = PathBuf::from(parser.value()?),
            Long("quiet") | Short('q') => quiet = true,
            Long("account") => account = Some(parser.value()?.string()?),
            Long("no-browser") => no_browser = true,
            Long("new-account") => new_account = true,
            Long("claude-permission-mode") => permission_mode = Some(parser.value()?.string()?),
            Long("claude-strip-api-key") => strip_api_key = true,
            Value(value) => prompt.push(value.string()?),
            _ => return Err(arg.unexpected().into()),
        }
    }
    if matches!(
        prompt.first().map(String::as_str),
        Some("login" | "logout" | "models")
    ) && prompt.get(1).is_some_and(|p| p == "chatgpt")
    {
        if prompt.len() != 2 {
            return Err("unexpected ChatGPT command arguments".into());
        }
        let store = Store::default();
        match prompt[0].as_str() {
            "login" => {
                if new_account && account.is_some() {
                    return Err("--new-account conflicts with --account".into());
                }
                auth::login(&store, account.as_deref(), new_account, no_browser)?;
            }
            "logout" => store.logout(account.as_deref())?,
            "models" => {
                for (slug, name) in store
                    .session(account.as_deref())?
                    .models(&auth::api_base())?
                {
                    println!("{slug}  {name}");
                }
            }
            _ => unreachable!(),
        }
        return Ok(ExitCode::SUCCESS);
    }
    if no_browser || new_account {
        return Err("--no-browser and --new-account require harn login chatgpt".into());
    }
    if max_turns == 0 {
        return Err("--max-turns must be positive".into());
    }
    let mut text = prompt.join(" ");
    if !io::stdin().is_terminal() {
        let mut piped = String::new();
        io::stdin().read_to_string(&mut piped)?;
        if !piped.trim().is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&piped);
        }
    }
    if text.trim().is_empty() {
        println!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    let cwd = cwd.canonicalize()?;
    if !cwd.is_dir() {
        return Err("--cwd must be a directory".into());
    }
    let mut config = Config::load()?;
    let model: ModelRef = model
        .or(config.default_model.clone())
        .unwrap_or_else(|| harn::DEFAULT_MODEL.into())
        .parse()?;
    let backend = if model.provider == "claude-code" {
        if let Some(mode) = permission_mode {
            config.claude_code.permission_mode = mode;
        }
        Backend::ClaudeCode(ClaudeCode::new(config.claude_code, strip_api_key))
    } else {
        Backend::Native(from_model_ref_with_account(
            &model,
            &config,
            account.as_deref(),
        )?)
    };
    let tools = match selected {
        Some(s) => tools::select(&s)?,
        None => tools::default_tools(),
    };
    let mut agent = Agent::with_backend(backend, model, tools, cwd);
    agent.max_turns = max_turns;
    let cancel = agent.cancel.clone();
    ctrlc::set_handler(move || {
        if cancel.swap(true, Ordering::SeqCst) {
            std::process::exit(130);
        }
    })?;
    let dim = io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let status = |line: &str| {
        if dim {
            eprintln!("\x1b[2m{line}\x1b[0m");
        } else {
            eprintln!("{line}");
        }
    };
    let mut stdout = io::stdout().lock();
    let mut write_error = None;
    let mut needs_newline = false;
    let result = agent.prompt(text, &mut |event| {
        if quiet {
            return;
        }
        match event {
            AgentEvent::Provider(Event::TextDelta(text)) => {
                if !text.is_empty() {
                    needs_newline = !text.ends_with('\n');
                }
                if let Err(e) = stdout
                    .write_all(text.as_bytes())
                    .and_then(|_| stdout.flush())
                {
                    write_error = Some(e);
                }
            }
            AgentEvent::ToolStart { name, args, .. } => {
                let detail = if name.eq_ignore_ascii_case("bash") {
                    args["description"].as_str()
                } else {
                    args["path"].as_str().or(args["file_path"].as_str())
                }
                .unwrap_or("");
                let detail = detail.lines().next().unwrap_or("");
                if name.eq_ignore_ascii_case("bash") {
                    status(&format!("● {name}: {detail}"));
                } else {
                    status(&format!("● {name} {detail}"));
                }
            }
            AgentEvent::TurnEnd { status: line, .. } => status(&line),
            _ => {}
        }
    });
    if quiet
        && let Some(message) = agent
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
    {
        for block in &message.content {
            if let Block::Text { text } = block {
                stdout.write_all(text.as_bytes())?;
                if !text.is_empty() {
                    needs_newline = !text.ends_with('\n');
                }
            }
        }
    }
    if needs_newline {
        writeln!(stdout)?;
    }
    if let Some(e) = write_error {
        return Err(e.into());
    }
    if agent.cancel.load(Ordering::Relaxed) {
        return Ok(ExitCode::from(130));
    }
    result?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("harn: {err}");
            ExitCode::FAILURE
        }
    }
}
