use harn::{
    agent::{Agent, AgentEvent},
    message::{Block, StopReason, Usage},
    provider::Event,
};
use serde_json::json;
use std::io::{self, IsTerminal, Write};

use super::{args::Result, markdown::Markdown, ui};

pub(super) const PRICE_NOTE: &str =
    "[harn] pricing refresh unavailable. Using saved prices where available.";

pub fn status(line: &str) -> Result<()> {
    let line = harn::terminal::stderr(line);
    let mut err = io::stderr().lock();
    if io::stderr().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("HARN_PLAIN").is_none()
    {
        writeln!(err, "\x1b[2m{line}\x1b[0m")?;
    } else {
        writeln!(err, "{line}")?;
    }
    Ok(())
}

pub fn json_line(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

pub fn result(
    text: &str,
    usage: Usage,
    session: Option<&str>,
    is_error: bool,
    cost: (Option<f64>, Option<&str>),
    session_cost: Option<f64>,
) -> Result<()> {
    json_line(
        &json!({"type":"result","data":{"text":text,"usage":usage,"session":session,"is_error":is_error,"cost_usd":cost.0,"cost_source":cost.1,"session_cost_usd":session_cost}}),
    )
}

pub fn failure(message: &str, json: bool, session: Option<&str>) -> Result<()> {
    eprintln!("harn: {}", harn::terminal::stderr(message));
    if json {
        json_line(&AgentEvent::Error(message.into()))?;
        result("", Usage::default(), session, true, (None, None), None)?;
    }
    Ok(())
}

pub struct TurnOutput {
    json: bool,
    quiet: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    filter: harn::terminal::Filter,
    continuation: bool,
    pub usage: Usage,
    pub done_text: String,
    needs_newline: bool,
    pub error_seen: bool,
    write_error: Option<Box<dyn std::error::Error>>,
    // Present only when both streams are terminals and styling is allowed.
    markdown: Option<Markdown>,
    spinner: Option<ui::Spinner>,
}

impl TurnOutput {
    pub fn new(
        json: bool,
        quiet: bool,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            json,
            quiet,
            cancel,
            filter: Default::default(),
            continuation: false,
            usage: Usage::default(),
            done_text: String::new(),
            needs_newline: false,
            error_seen: false,
            write_error: None,
            markdown: None,
            spinner: None,
        }
        .styled(!json && !quiet && ui::rich())
    }

    fn styled(mut self, rich: bool) -> Self {
        if rich {
            let width = super::editor::terminal_width(&io::stdout());
            self.markdown = Some(Markdown::new(width.saturating_sub(1)));
            self.spinner = Some(ui::Spinner::start("Thinking"));
        }
        self
    }

    fn print(&mut self, text: &str) {
        let mut out = io::stdout().lock();
        self.write_error = out
            .write_all(text.as_bytes())
            .and_then(|_| out.flush())
            .err()
            .map(Into::into);
    }

    // Finish streamed text on stdout before displaying any subsequent diagnostic
    // on stderr, including when both streams share the same terminal or file.
    fn end_text(&mut self) {
        if let Some(md) = &mut self.markdown {
            let rest = md.finish();
            if !rest.is_empty() && self.write_error.is_none() {
                self.print(&rest);
            }
            return;
        }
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
        let visible = match &event {
            AgentEvent::Provider(Event::TextDelta(text)) => !text.is_empty(),
            AgentEvent::Provider(_) => false,
            _ => true,
        };
        if visible && let Some(spinner) = &self.spinner {
            spinner.pause();
        }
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
                if !self.continuation {
                    self.done_text.clear();
                }
                for block in &message.content {
                    if let Block::Text { text } = block {
                        self.done_text.push_str(text);
                    }
                }
                self.continuation = message.stop_reason == Some(StopReason::Length)
                    && !message
                        .content
                        .iter()
                        .any(|block| matches!(block, Block::ToolCall { .. }));
                self.usage += message.usage.unwrap_or_default();
            }
            AgentEvent::TurnEnd { cumulative, .. } => self.usage = *cumulative,
            AgentEvent::Provider(Event::TextDelta(text)) if !text.is_empty() => {
                self.needs_newline = !text.ends_with('\n');
            }
            AgentEvent::Compacted { messages, tokens } if self.write_error.is_none() => {
                self.write_error = status(&format!(
                    "[harn] compacted {messages} messages into a {tokens}-token summary"
                ))
                .err();
            }
            AgentEvent::Error(_) => self.error_seen = true,
            AgentEvent::Retry(line) | AgentEvent::HookMessage(line)
                if self.write_error.is_none() =>
            {
                self.write_error = status(line).err();
            }
            _ => {}
        }
        if self.write_error.is_none() {
            if self.json {
                self.write_error = json_line(&event).err();
            } else if !self.quiet {
                match event {
                    AgentEvent::Provider(Event::TextDelta(text)) => {
                        let text = if io::stdout().is_terminal() {
                            self.filter.push(&text)
                        } else {
                            text
                        };
                        let text = match &mut self.markdown {
                            Some(md) => md.push(&text),
                            None => text,
                        };
                        self.print(&text);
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
                        if let Some(spinner) = &self.spinner {
                            let line = ui::tool_line(
                                &harn::terminal::stderr(&name),
                                &harn::terminal::stderr(detail),
                            );
                            eprintln!("{line}");
                            spinner.resume(&format!("Running {name}"));
                        } else {
                            let separator = if bash { ": " } else { " " };
                            self.write_error =
                                status(&format!("● {name}{separator}{detail}")).err();
                        }
                    }
                    AgentEvent::ToolEnd {
                        output, is_error, ..
                    } if self.spinner.is_some() => {
                        let width = super::editor::terminal_width(&io::stderr());
                        let text = harn::terminal::stderr(&output);
                        eprintln!("{}", ui::preview(&text, is_error, width));
                        self.spinner.as_ref().unwrap().resume("Thinking");
                    }
                    AgentEvent::TurnEnd { status: line, .. } => {
                        self.write_error = status(&line).err();
                        if let Some(spinner) = &self.spinner {
                            spinner.resume("Thinking");
                        }
                    }
                    _ => {}
                }
            }
        }
        if self.write_error.is_some() {
            self.cancel
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub fn finish(mut self, agent: &Agent, error: bool) -> Result<()> {
        self.spinner = None;
        self.end_text();
        if let Some(e) = self.write_error {
            return Err(e);
        }
        let text = self.done_text;
        if self.json {
            result(
                &text,
                self.usage,
                agent.session.as_ref().map(|s| s.header.id.as_str()),
                error,
                agent.meter.prompt_cost(),
                agent.meter.session_cost(),
            )
        } else {
            let mut out = io::stdout().lock();
            if self.quiet {
                out.write_all(harn::terminal::stdout(&text).as_bytes())?;
                if !text.is_empty() && !text.ends_with('\n') {
                    writeln!(out)?;
                }
            }
            out.flush()?;
            Ok(())
        }
    }
}
