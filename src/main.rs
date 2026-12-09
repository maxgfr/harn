use harn::{
    agent::{Agent, AgentEvent},
    config::Config,
    message::{Block, Role},
    provider::{Event, ModelRef, from_model_ref},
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

Options:
  -m, --model PROVIDER/MODEL  Model (config default or anthropic/claude-sonnet-5-5)
      --tools LIST            Comma-separated tools (default: read,write,edit,bash)
      --max-turns N           Maximum model turns (default: 100)
      --cwd DIR               Working directory (default: current directory)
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
            Value(value) => prompt.push(value.string()?),
            _ => return Err(arg.unexpected().into()),
        }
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
    let config = Config::load()?;
    let model: ModelRef = model
        .or(config.default_model.clone())
        .unwrap_or_else(|| harn::DEFAULT_MODEL.into())
        .parse()?;
    let provider = from_model_ref(&model, &config)?;
    let tools = match selected {
        Some(s) => tools::select(&s)?,
        None => tools::default_tools(),
    };
    let mut agent = Agent::new(provider, model, tools, cwd);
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
                let detail = if name == "bash" {
                    args["description"].as_str()
                } else {
                    args["path"].as_str()
                }
                .unwrap_or("");
                let detail = detail.lines().next().unwrap_or("");
                if name == "bash" {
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
