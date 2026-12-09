use harn::{
    agent::{Agent, AgentEvent},
    message::{Block, Role, Usage},
    provider::Event,
};
use serde_json::json;
use std::io::{self, IsTerminal, Write};

use super::args::Result;

pub fn status(line: &str) {
    if io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        eprintln!("\x1b[2m{line}\x1b[0m");
    } else {
        eprintln!("{line}");
    }
}

pub fn json_line(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

pub fn result(text: &str, usage: Usage, session: Option<&str>, is_error: bool) -> Result<()> {
    json_line(
        &json!({"type":"result","data":{"text":text,"usage":usage,"session":session,"is_error":is_error}}),
    )
}

pub fn failure(message: &str, json: bool, session: Option<&str>) -> Result<()> {
    eprintln!("harn: {message}");
    if json {
        json_line(&AgentEvent::Error(message.into()))?;
        result("", Usage::default(), session, true)?;
    }
    Ok(())
}

pub struct TurnOutput {
    json: bool,
    quiet: bool,
    pub usage: Usage,
    pub done_text: String,
    needs_newline: bool,
    pub error_seen: bool,
    write_error: Option<Box<dyn std::error::Error>>,
}

impl TurnOutput {
    pub fn new(json: bool, quiet: bool) -> Self {
        Self {
            json,
            quiet,
            usage: Usage::default(),
            done_text: String::new(),
            needs_newline: false,
            error_seen: false,
            write_error: None,
        }
    }

    // Finish streamed text on stdout before displaying any subsequent diagnostic
    // on stderr, including when both streams share the same terminal or file.
    fn end_text(&mut self) {
        if self.json || self.quiet || !self.needs_newline || self.write_error.is_some() {
            return;
        }
        let mut out = io::stdout().lock();
        self.write_error = out
            .write_all(b"\n")
            .and_then(|_| out.flush())
            .err()
            .map(Into::into);
        self.needs_newline = false;
    }

    pub fn event(&mut self, event: AgentEvent) {
        if matches!(
            &event,
            AgentEvent::Provider(Event::Done(_))
                | AgentEvent::ToolStart { .. }
                | AgentEvent::TurnEnd { .. }
                | AgentEvent::Retry(_)
                | AgentEvent::Error(_)
        ) {
            self.end_text();
        }
        match &event {
            AgentEvent::Provider(Event::Done(message)) => {
                self.done_text = message
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        Block::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                self.usage += message.usage.unwrap_or_default();
            }
            AgentEvent::TurnEnd { cumulative, .. } => self.usage = *cumulative,
            AgentEvent::Provider(Event::TextDelta(text)) if !text.is_empty() => {
                self.needs_newline = !text.ends_with('\n');
            }
            AgentEvent::Error(_) => self.error_seen = true,
            AgentEvent::Retry(line) => {
                status(line);
            }
            _ => {}
        }
        if self.write_error.is_some() {
            return;
        }
        if self.json {
            self.write_error = json_line(&event).err();
        } else if !self.quiet {
            match event {
                AgentEvent::Provider(Event::TextDelta(text)) => {
                    let mut out = io::stdout().lock();
                    self.write_error = out
                        .write_all(text.as_bytes())
                        .and_then(|_| out.flush())
                        .err()
                        .map(Into::into);
                }
                AgentEvent::ToolStart { name, args, .. } => {
                    let bash = name.eq_ignore_ascii_case("bash");
                    let detail = if bash {
                        args["description"].as_str()
                    } else {
                        args["path"].as_str().or(args["file_path"].as_str())
                    }
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                    let separator = if bash { ": " } else { " " };
                    status(&format!("● {name}{separator}{detail}"));
                }
                AgentEvent::TurnEnd { status: line, .. } => status(&line),
                _ => {}
            }
        }
    }

    pub fn finish(
        mut self,
        agent: &Agent,
        start: usize,
        error: bool,
        compacting: bool,
    ) -> Result<()> {
        self.end_text();
        if let Some(e) = self.write_error {
            return Err(e);
        }
        let text = if compacting {
            self.done_text
        } else {
            agent
                .messages
                .get(start..)
                .and_then(|messages| messages.iter().rev().find(|m| m.role == Role::Assistant))
                .map(|m| {
                    m.content
                        .iter()
                        .filter_map(|b| match b {
                            Block::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<String>()
                })
                .unwrap_or(self.done_text)
        };
        if self.json {
            result(
                &text,
                self.usage,
                agent.session.as_ref().map(|s| s.header.id.as_str()),
                error,
            )
        } else {
            let mut out = io::stdout().lock();
            if self.quiet {
                out.write_all(text.as_bytes())?;
                if !text.is_empty() && !text.ends_with('\n') {
                    writeln!(out)?;
                }
            }
            out.flush()?;
            Ok(())
        }
    }
}
