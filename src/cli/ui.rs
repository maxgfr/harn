//! Terminal-only presentation: Markdown styling, a progress spinner and tool previews.
//! Callers use these only when both output streams are terminals, so piped and
//! JSON output stay byte-identical.
use std::{
    io::{self, IsTerminal, Write},
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const ITALIC: &str = "\x1b[3m";
const CODE: &str = "\x1b[36m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const RESET: &str = "\x1b[0m";

/// Styled output requires terminals on stdout and stderr and no opt-out.
pub(super) fn rich() -> bool {
    io::stdout().is_terminal()
        && io::stderr().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("HARN_PLAIN").is_none()
}

/// Line-committed Markdown renderer for already filtered model text.
#[derive(Default)]
pub(super) struct Markdown {
    pending: String,
    fence: Option<String>,
}

impl Markdown {
    pub(super) fn push(&mut self, text: &str) -> String {
        self.pending.push_str(text);
        let mut out = String::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            out.push_str(&self.line(line.trim_end_matches(['\n', '\r'])));
            out.push('\n');
        }
        out
    }

    /// Render the unfinished last line, ending it with a newline.
    pub(super) fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let line = std::mem::take(&mut self.pending);
        format!("{}\n", self.line(&line))
    }

    fn line(&mut self, line: &str) -> String {
        let trimmed = line.trim_start();
        if let Some(marks) = &self.fence {
            if trimmed.starts_with(marks.as_str())
                && trimmed.trim_start_matches('`').trim().is_empty()
            {
                self.fence = None;
                return format!("{DIM}{line}{RESET}");
            }
            return format!("{CODE}{line}{RESET}");
        }
        if trimmed.starts_with("```") {
            let marks: String = trimmed.chars().take_while(|&c| c == '`').collect();
            self.fence = Some(marks);
            return format!("{DIM}{line}{RESET}");
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            return format!("{BOLD}{}{RESET}", inline(trimmed[hashes..].trim(), BOLD));
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            return format!(
                "{DIM}│{RESET} {ITALIC}{}{RESET}",
                inline(quote.trim_start(), ITALIC)
            );
        }
        if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') {
            return format!("{DIM}{}{RESET}", "─".repeat(40));
        }
        let indent = &line[..line.len() - trimmed.len()];
        for bullet in ["- ", "* ", "+ "] {
            if let Some(item) = trimmed.strip_prefix(bullet) {
                return format!("{indent}• {}", inline(item, ""));
            }
        }
        format!("{indent}{}", inline(trimmed, ""))
    }
}

/// Style `code` and **bold** spans; `base` restores the surrounding style.
fn inline(text: &str, base: &str) -> String {
    let mut out = String::new();
    let (mut code, mut bold) = (false, false);
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            code = !code;
            out.push_str(if code { CODE } else { RESET });
            if !code {
                out.push_str(base);
                if bold {
                    out.push_str(BOLD);
                }
            }
            rest = &rest[1..];
        } else if !code && rest.starts_with("**") {
            bold = !bold;
            out.push_str(if bold { BOLD } else { RESET });
            if !bold {
                out.push_str(base);
            }
            rest = &rest[2..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if code || bold {
        out.push_str(RESET);
        out.push_str(base);
    }
    out
}

pub(super) fn tool_line(name: &str, detail: &str) -> String {
    format!("{GREEN}●{RESET} {BOLD}{name}{RESET} {DIM}{detail}{RESET}")
}

/// One dim line summarizing a tool result, or red for errors.
pub(super) fn preview(output: &str, is_error: bool, width: usize) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    let first = lines
        .first()
        .map_or("(no output)".into(), |l| l.trim().replace('\t', " "));
    let first = first.as_str();
    let room = width.saturating_sub(16).max(20);
    let mut shown: String = first.chars().take(room).collect();
    if first.chars().count() > room {
        shown.push('…');
    }
    if lines.len() > 1 {
        shown.push_str(&format!(" (+{} lines)", lines.len() - 1));
    }
    let color = if is_error { RED } else { DIM };
    format!("  {color}⎿ {shown}{RESET}")
}

#[derive(Default)]
struct SpinState {
    active: bool,
    shown: bool,
    stop: bool,
    label: String,
}

type Shared = Arc<(Mutex<SpinState>, Condvar)>;

/// Background spinner on stderr. Pause it before writing anything else.
pub(super) struct Spinner {
    state: Shared,
    thread: Option<JoinHandle<()>>,
}

// The running spinner, so prompts outside the event stream can hide it.
static CURRENT: Mutex<Option<Shared>> = Mutex::new(None);

pub(super) fn pause_current() {
    if let Some(state) = CURRENT.lock().unwrap().as_ref() {
        pause(state);
    }
}

fn pause(state: &Shared) {
    let mut state = state.0.lock().unwrap();
    state.active = false;
    if state.shown {
        let _ = write!(io::stderr(), "\r\x1b[2K");
        let _ = io::stderr().flush();
        state.shown = false;
    }
}

impl Spinner {
    pub(super) fn start(label: &str) -> Self {
        let state = Arc::new((
            Mutex::new(SpinState {
                active: true,
                label: label.into(),
                ..Default::default()
            }),
            Condvar::new(),
        ));
        let shared = state.clone();
        let started = Instant::now();
        let thread = std::thread::spawn(move || {
            const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            let (lock, wake) = &*shared;
            let mut state = lock.lock().unwrap();
            for tick in 0.. {
                if state.stop {
                    break;
                }
                if state.active {
                    let secs = started.elapsed().as_secs();
                    let frame = FRAMES[tick % FRAMES.len()];
                    let mut err = io::stderr().lock();
                    let _ = write!(
                        err,
                        "\r\x1b[2K{DIM}{frame} {}… {secs}s · ctrl-c to interrupt{RESET}",
                        state.label
                    );
                    let _ = err.flush();
                    state.shown = true;
                }
                state = wake
                    .wait_timeout(state, Duration::from_millis(100))
                    .unwrap()
                    .0;
            }
        });
        *CURRENT.lock().unwrap() = Some(state.clone());
        Self {
            state,
            thread: Some(thread),
        }
    }

    pub(super) fn pause(&self) {
        pause(&self.state);
    }

    pub(super) fn resume(&self, label: &str) {
        let mut state = self.state.0.lock().unwrap();
        state.active = true;
        state.label = label.into();
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        CURRENT.lock().unwrap().take();
        self.pause();
        self.state.0.lock().unwrap().stop = true;
        self.state.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_styles_complete_lines_only() {
        let mut md = Markdown::default();
        assert_eq!(
            md.push("# Title\nsome `x` and **b"),
            "\x1b[1mTitle\x1b[0m\n"
        );
        assert_eq!(
            md.push("old**\n"),
            "some \x1b[36mx\x1b[0m and \x1b[1mbold\x1b[0m\n"
        );
        assert_eq!(
            md.push("- item\n> q\n"),
            "• item\n\x1b[2m│\x1b[0m \x1b[3mq\x1b[0m\n"
        );
        assert_eq!(md.finish(), "");
    }

    #[test]
    fn fences_keep_their_content_literal() {
        let mut md = Markdown::default();
        let out = md.push("```rust\n# not a heading **x**\n```\nafter\n");
        assert_eq!(
            out,
            "\x1b[2m```rust\x1b[0m\n\x1b[36m# not a heading **x**\x1b[0m\n\x1b[2m```\x1b[0m\nafter\n"
        );
        assert_eq!(md.push("tail"), "");
        assert_eq!(md.finish(), "tail\n");
    }

    #[test]
    fn previews_summarize_first_line() {
        assert_eq!(
            preview("a\n\nb\nc", false, 80),
            "  \x1b[2m⎿ a (+2 lines)\x1b[0m"
        );
        assert_eq!(preview("", true, 80), "  \x1b[31m⎿ (no output)\x1b[0m");
    }
}
