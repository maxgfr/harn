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

const THINKING: &str = "Thinking";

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
    /// The answer: text without a label, or labelled as the answer.
    done_text: String,
    /// All the text, which is the answer when none is labelled so.
    progress: String,
    answered: bool,
    needs_newline: bool,
    pub error_seen: bool,
    write_error: Option<Box<dyn std::error::Error>>,
    // Present only when both streams are terminals and styling is allowed.
    markdown: Option<Markdown>,
    spinner: Option<ui::Spinner>,
    // Styled terminals only: show every tool call and meter line (verbose)
    // or only failures and a closing summary (clear).
    verbose: bool,
    // What the spinner says, the running calls (id, name, label), the number of
    // calls and the start.
    label: String,
    running: Vec<(String, String, String)>,
    calls: usize,
    bash_only: bool,
    started: std::time::Instant,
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
            done_text: String::new(),
            progress: String::new(),
            answered: false,
            needs_newline: false,
            error_seen: false,
            write_error: None,
            markdown: None,
            spinner: None,
            verbose: true,
            label: THINKING.into(),
            running: Vec::new(),
            calls: 0,
            bash_only: true,
            started: std::time::Instant::now(),
        }
        .styled(!json && !quiet && ui::rich())
    }

    /// Clear display: hide successful tool calls and per-turn meters.
    pub fn clear(mut self, clear: bool) -> Self {
        self.verbose = !clear;
        self
    }

    fn styled(mut self, rich: bool) -> Self {
        if rich {
            let width = super::editor::terminal_width(&io::stdout());
            self.markdown = Some(Markdown::new(width.saturating_sub(1)));
            self.spinner = Some(ui::Spinner::start(THINKING));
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
            AgentEvent::Provider(event) => matches!(event, Event::Done(_)),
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
                    self.progress.clear();
                    self.answered = false;
                }
                // Some models label the text before a tool call or an answer. When
                // there is an answer, the rest is not part of it, also when the output
                // limit cut between them.
                let phases = message.replay.as_ref().map(|r| &r.phases);
                for (index, block) in message.content.iter().enumerate() {
                    let Block::Text { text } = block else {
                        continue;
                    };
                    let phase = phases.and_then(|p| p.get(&index));
                    self.answered |= phase.is_some_and(|p| p == "final_answer");
                    if phase.is_none_or(|p| p == "final_answer") {
                        self.done_text.push_str(text);
                    }
                    self.progress.push_str(text);
                }
                self.continuation = message.stop_reason == Some(StopReason::Length)
                    && !message
                        .content
                        .iter()
                        .any(|block| matches!(block, Block::ToolCall { .. }));
                // An open code block goes on only in an answer cut at the output limit.
                if !self.continuation
                    && let Some(md) = &mut self.markdown
                {
                    md.close();
                }
                self.label = THINKING.into();
            }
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
                if let (AgentEvent::Retry(_), Some(md)) = (&event, &mut self.markdown) {
                    md.close();
                }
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
                            Some(md) => {
                                let ready = md.push(&text);
                                // Text waits for the end of its line; show how it grows.
                                self.label = match md.pending() {
                                    "" => "Writing".into(),
                                    line => ui::tail(line, 40),
                                };
                                ready
                            }
                            None => text,
                        };
                        if let Some(spinner) = self.spinner.as_ref().filter(|_| !text.is_empty()) {
                            spinner.pause();
                        }
                        self.print(&text);
                    }
                    AgentEvent::ToolStart { id, name, args } => {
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
                        if self.spinner.is_some() {
                            self.calls += 1;
                            self.bash_only &= bash;
                            if self.verbose {
                                let line = ui::tool_line(
                                    &harn::terminal::stderr(&name),
                                    &harn::terminal::stderr(detail),
                                );
                                eprintln!("{line}");
                                self.label = format!("Running {name}");
                            } else {
                                // Clear display: the spinner names the action.
                                let label = match detail {
                                    "" if bash => args["command"]
                                        .as_str()
                                        .and_then(|c| c.lines().next())
                                        .unwrap_or("bash"),
                                    "" => name.as_str(),
                                    detail => detail,
                                };
                                let label: String = label.chars().take(60).collect();
                                let label = harn::terminal::stderr(&label);
                                self.label = label;
                            }
                            let name = harn::terminal::stderr(&name);
                            self.running.push((id, name, self.label.clone()));
                        } else {
                            let separator = if bash { ": " } else { " " };
                            self.write_error =
                                status(&format!("● {name}{separator}{detail}")).err();
                        }
                    }
                    AgentEvent::ToolEnd {
                        id,
                        output,
                        is_error,
                    } if self.spinner.is_some() => {
                        let width = super::editor::terminal_width(&io::stderr());
                        let text = harn::terminal::stderr(&output);
                        // Several calls can run at once.
                        let call = self.running.iter().position(|(run, ..)| *run == id);
                        let (_, name, label) =
                            call.map(|i| self.running.remove(i)).unwrap_or_default();
                        if self.verbose {
                            eprintln!("{}", ui::preview(&text, is_error, width));
                        } else if is_error {
                            eprintln!("{}", ui::failure(&name, &label, &text, width));
                        }
                        self.label = match self.running.last() {
                            Some((.., label)) => label.clone(),
                            None => THINKING.into(),
                        };
                    }
                    AgentEvent::TurnEnd { status: line, .. } => {
                        // Clear display: the status lines under the prompt show usage.
                        if self.verbose || self.spinner.is_none() {
                            self.write_error = status(&line).err();
                        }
                        self.running.clear();
                        self.label = THINKING.into();
                    }
                    AgentEvent::Retry(_) => self.label = THINKING.into(),
                    _ => {}
                }
            }
        }
        // Everything above ends its line, so the spinner can have the next one. The
        // caller prints after an error.
        if let Some(spinner) = self.spinner.as_ref().filter(|_| !self.error_seen) {
            spinner.resume(&self.label);
        }
        if self.write_error.is_some() {
            self.cancel
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    fn answer(&mut self) -> &mut String {
        if self.answered {
            &mut self.done_text
        } else {
            &mut self.progress
        }
    }

    /// `changes` counts the files and lines the turn changed.
    pub fn finish(mut self, agent: &Agent, error: bool, changes: Option<String>) -> Result<()> {
        let styled = self.spinner.take().is_some();
        self.end_text();
        if let Some(e) = self.write_error {
            return Err(e);
        }
        let changes = changes.filter(|_| styled && self.calls > 0);
        if let Some(changes) = changes.as_ref().filter(|_| self.verbose) {
            eprintln!("\x1b[2m· {changes}\x1b[0m");
        }
        if styled && !self.verbose && self.calls > 0 {
            let what = match (self.bash_only, self.calls) {
                (true, 1) => "command",
                (true, _) => "commands",
                (false, 1) => "tool call",
                (false, _) => "tool calls",
            };
            let secs = self.started.elapsed().as_secs();
            let time = if secs >= 60 {
                format!("{}m{:02}s", secs / 60, secs % 60)
            } else {
                format!("{secs}s")
            };
            let changes = changes.map(|c| format!(" · {c}")).unwrap_or_default();
            eprintln!("\x1b[2m· {} {what} · {time}{changes}\x1b[0m", self.calls);
        }
        let text = std::mem::take(self.answer());
        if self.json {
            result(
                &text,
                agent.meter.prompt_usage(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use harn::message::{Message, Replay};

    #[test]
    fn the_final_text_leaves_out_what_was_said_on_the_way() {
        let mut message = Message::assistant(&"test/model".parse().unwrap());
        message.content = ["Looking at the tests.", "Fixed."]
            .map(|text| Block::Text { text: text.into() })
            .into();
        let run = |phases: &[(usize, &str)]| {
            let mut message = message.clone();
            message.replay = Some(Replay {
                phases: phases.iter().map(|(i, p)| (*i, p.to_string())).collect(),
                ..Default::default()
            });
            let mut output = TurnOutput::new(false, true, Default::default());
            output.event(AgentEvent::Provider(Event::Done(message)));
            output.answer().clone()
        };
        assert_eq!(run(&[(0, "commentary"), (1, "final_answer")]), "Fixed.");
        // Without an answer, or without labels, everything counts.
        let all = "Looking at the tests.Fixed.";
        assert_eq!(run(&[(0, "commentary"), (1, "commentary")]), all);
        assert_eq!(run(&[]), all);
    }

    #[test]
    fn progress_cut_at_the_output_limit_is_not_part_of_the_answer() {
        let part = |text: &str, phase: &str, stop| {
            let mut message = Message::assistant(&"test/model".parse().unwrap());
            message.content = vec![Block::Text { text: text.into() }];
            message.stop_reason = Some(stop);
            message.replay = Some(Replay {
                phases: [(0, phase.to_string())].into(),
                ..Default::default()
            });
            AgentEvent::Provider(Event::Done(message))
        };
        let run = |parts: &[(&str, &str, StopReason)]| {
            let mut output = TurnOutput::new(false, true, Default::default());
            for (text, phase, stop) in parts {
                output.event(part(text, phase, *stop));
            }
            output.answer().clone()
        };
        let (cut, end) = (StopReason::Length, StopReason::Stop);
        let progress = ("Looking.", "commentary", cut);
        assert_eq!(run(&[progress, ("Fixed.", "final_answer", end)]), "Fixed.");
        assert_eq!(
            run(&[("Fix", "final_answer", cut), ("ed.", "final_answer", end)]),
            "Fixed."
        );
        assert_eq!(
            run(&[progress, ("Done.", "commentary", end)]),
            "Looking.Done."
        );
    }
}
