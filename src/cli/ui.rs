//! Terminal-only presentation: a progress spinner and tool previews.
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
    fn previews_summarize_first_line() {
        assert_eq!(
            preview("a\n\nb\nc", false, 80),
            "  \x1b[2m⎿ a (+2 lines)\x1b[0m"
        );
        assert_eq!(preview("", true, 80), "  \x1b[31m⎿ (no output)\x1b[0m");
    }
}
