//! Terminal-only presentation: a progress spinner and tool previews.
//! Callers use these only when both output streams are terminals, so piped and
//! JSON output stay byte-identical.
use std::{
    io::{self, IsTerminal, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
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

/// One red line for a failed tool call in the clear display.
pub(super) fn failure(name: &str, label: &str, output: &str, width: usize) -> String {
    let first = output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("failed");
    let line = format!("✗ {name}: {label} — {}", first.replace('\t', " "));
    let shown: String = line.chars().take(width.saturating_sub(1).max(20)).collect();
    format!("{RED}{shown}{RESET}")
}

/// Most lines `/diff` prints, and most characters of each.
const DIFF_LINES: usize = 400;
const DIFF_COLUMNS: usize = 400;

/// A git diff for the terminal; `more` says that it was already cut.
pub(super) fn diff(text: &str, more: bool, colour: bool) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    // The marks of a file header look like changed lines.
    let mut header = false;
    for line in lines.by_ref().take(DIFF_LINES) {
        if line.starts_with("diff --git ") {
            header = true;
        } else if line.starts_with("@@") {
            header = false;
        }
        let style = match line.as_bytes().first() {
            _ if header => BOLD,
            Some(b'+') => GREEN,
            Some(b'-') => RED,
            Some(b'@') => DIM,
            _ => "",
        };
        let mut shown: String = line.chars().take(DIFF_COLUMNS).collect();
        shown = harn::terminal::Filter::default().push(&shown);
        if line.chars().nth(DIFF_COLUMNS).is_some() {
            shown.push('…');
        }
        if colour && !style.is_empty() {
            shown = format!("{style}{shown}{RESET}");
        }
        out.push_str(&shown);
        out.push('\n');
    }
    let left = lines.count();
    if left > 0 || more {
        let rest = match more {
            true => "the diff goes on".into(),
            false => format!("{left} more lines"),
        };
        out.push_str(&format!("… {rest}\n"));
    }
    out
}

#[derive(Default)]
struct SpinState {
    active: bool,
    shown: bool,
    stop: bool,
    label: String,
    // Text typed during the turn, shown until it is sent to the model.
    typing: Option<String>,
}

type Shared = Arc<(Mutex<SpinState>, Condvar)>;

/// Cut the spinner's line: a wrapped one could not be erased.
fn one_row(line: &str, width: usize) -> String {
    super::editor::cut(line, width.saturating_sub(1))
}

/// The end of a line that is still being written, at most `max` characters of it.
pub(super) fn tail(line: &str, max: usize) -> String {
    let line = line.trim().replace('\t', " ");
    match line.chars().count().saturating_sub(max) {
        0 => line,
        cut => format!("…{}", line.chars().skip(cut).collect::<String>()),
    }
}

/// Background spinner on stderr. Pause it before writing anything else.
pub(super) struct Spinner {
    state: Shared,
    thread: Option<JoinHandle<()>>,
}

// The running spinner, so prompts outside the event stream can hide it.
static CURRENT: Mutex<Option<Shared>> = Mutex::new(None);
// Set while the REPL watches the keyboard: typed lines steer the running turn.
static STEERING: AtomicBool = AtomicBool::new(false);

pub(super) fn steering(on: bool) {
    STEERING.store(on, Ordering::Relaxed);
}

/// Hide the running spinner while `f` talks to the user.
pub(super) fn hidden<T>(f: impl FnOnce() -> T) -> T {
    let state = CURRENT.lock().unwrap().clone();
    let active = state.as_ref().is_some_and(pause);
    let result = f();
    if let Some(state) = state.filter(|_| active) {
        state.0.lock().unwrap().active = true;
    }
    result
}

/// Replace the spinner's hint with steering feedback; `None` restores it.
pub(super) fn set_typing(text: Option<String>) {
    if let Some(state) = CURRENT.lock().unwrap().as_ref() {
        state.0.lock().unwrap().typing = text;
        state.1.notify_all();
    }
}

/// Erase the spinner until it resumes; returns whether it was running.
fn pause(state: &Shared) -> bool {
    let mut state = state.0.lock().unwrap();
    let active = std::mem::take(&mut state.active);
    if state.shown {
        let _ = write!(io::stderr(), "\r\x1b[2K");
        let _ = io::stderr().flush();
        state.shown = false;
    }
    active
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
                    let tail = match &state.typing {
                        Some(text) if !text.is_empty() => text.clone(),
                        _ if STEERING.load(Ordering::Relaxed) => {
                            "esc to interrupt · type to steer".into()
                        }
                        _ => "ctrl-c to interrupt".into(),
                    };
                    let line = format!("{frame} {}… {secs}s · {tail}", state.label);
                    let line = one_row(&line, super::editor::terminal_width(&io::stderr()));
                    let mut err = io::stderr().lock();
                    let _ = write!(err, "\r\x1b[2K{DIM}{line}{RESET}");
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
    fn previews_summarize_first_line() {
        assert_eq!(
            preview("a\n\nb\nc", false, 80),
            "  \x1b[2m⎿ a (+2 lines)\x1b[0m"
        );
        assert_eq!(preview("", true, 80), "  \x1b[31m⎿ (no output)\x1b[0m");
    }

    #[test]
    fn the_spinner_keeps_to_one_row() {
        assert_eq!(one_row("⠋ Thinking… 1s", 80), "⠋ Thinking… 1s");
        let row = one_row(&"请先运行测试".repeat(10), 40);
        let columns: usize = row.chars().map(super::super::editor::char_width).sum();
        assert!(columns < 40, "{row}");
    }

    #[test]
    fn diffs_are_coloured_escaped_and_bounded() {
        let text = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\x1b[2J\n+new\n same\n";
        assert_eq!(
            diff(text, false, true),
            "\x1b[1mdiff --git a/x b/x\x1b[0m\n\x1b[1m--- a/x\x1b[0m\n\x1b[1m+++ b/x\x1b[0m\n\
             \x1b[2m@@ -1 +1 @@\x1b[0m\n\x1b[31m-old\x1b[0m\n\x1b[32m+new\x1b[0m\n same\n"
        );
        assert_eq!(diff("+a\x1b]0;t\x07b\n", false, false), "+ab\n");
        let long = format!("+{}\n", "y".repeat(500)).repeat(410);
        let shown = diff(&long, false, false);
        assert_eq!(shown.lines().count(), 401);
        assert!(shown.lines().all(|line| line.chars().count() <= 401));
        assert!(shown.ends_with("… 10 more lines\n"));
    }

    #[test]
    fn failures_name_the_action_and_first_error_line() {
        assert_eq!(
            failure("bash", "Run tests", "\n\terror: no such file\nmore", 80),
            "\x1b[31m✗ bash: Run tests — error: no such file\x1b[0m"
        );
        assert_eq!(
            failure("bash", "x", &"y".repeat(100), 30).chars().count(),
            "\x1b[31m".len() + 29 + "\x1b[0m".len()
        );
    }
}
