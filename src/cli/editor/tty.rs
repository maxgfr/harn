use super::{Input, Prompt, ReadEvent, Terminal, edit, select};
use crate::cli::Signals;
use nix::{
    errno::Errno,
    poll::{PollFd, PollFlags, poll},
    sys::termios::{
        LocalFlags, SetArg::TCSANOW, SpecialCharacterIndices, Termios, cfmakeraw, tcgetattr,
        tcsetattr,
    },
};
use std::{
    collections::VecDeque,
    io::{self, IsTerminal, Write},
    os::fd::{AsFd, AsRawFd},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Line settings to restore while a running turn watches the keyboard.
static WATCHING: Mutex<Option<Termios>> = Mutex::new(None);
/// Set while a prompt waits for the keyboard; the watcher yields instead of relocking.
static PAUSED: AtomicBool = AtomicBool::new(false);

fn ready(fd: &impl AsFd, millis: u16) -> bool {
    let mut fds = [PollFd::new(fd.as_fd(), PollFlags::POLLIN)];
    matches!(poll(&mut fds, millis), Ok(n) if n > 0)
}

/// Give the terminal back to line input, for an approval prompt during a turn.
pub(in crate::cli) fn line_mode<T>(f: impl FnOnce() -> T) -> T {
    PAUSED.store(true, Ordering::SeqCst);
    let watching = WATCHING.lock().unwrap_or_else(|e| e.into_inner());
    let result = match watching.as_ref() {
        None => f(),
        Some(saved) => {
            let keys = tcgetattr(io::stdin());
            let _ = tcsetattr(io::stdin(), TCSANOW, saved);
            let result = f();
            if let Ok(keys) = keys {
                let _ = tcsetattr(io::stdin(), TCSANOW, &keys);
            }
            result
        }
    };
    drop(watching);
    PAUSED.store(false, Ordering::SeqCst);
    result
}

pub(in crate::cli) fn terminal_width(fd: &impl AsFd) -> usize {
    terminal_size(fd).0
}

/// Columns and rows of the terminal, or 80x24 when unknown.
fn terminal_size(fd: &impl AsFd) -> (usize, usize) {
    let mut size = nix::libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes a winsize to this valid pointer for the borrowed fd.
    let ok = unsafe { nix::libc::ioctl(fd.as_fd().as_raw_fd(), nix::libc::TIOCGWINSZ, &mut size) };
    match (ok == 0, usize::from(size.ws_col), usize::from(size.ws_row)) {
        (true, cols, rows) if cols > 0 => (cols, if rows > 0 { rows } else { 24 }),
        _ => (80, 24),
    }
}

pub(in crate::cli) struct Tty {
    signals: Arc<Signals>,
    interrupts: usize,
    pending: VecDeque<u8>,
    output: Box<dyn Write>,
}

impl Tty {
    pub(in crate::cli) fn new(signals: Arc<Signals>) -> io::Result<Self> {
        let interrupts = signals.prompt_interrupts.load(Ordering::SeqCst);
        Ok(Self {
            signals,
            interrupts,
            pending: VecDeque::new(),
            output: if io::stderr().is_terminal() {
                Box::new(io::stderr())
            } else {
                // Keep editor redraws on the terminal when diagnostics are redirected.
                let path = nix::unistd::ttyname(io::stdout())?;
                Box::new(std::fs::OpenOptions::new().write(true).open(path)?)
            },
        })
    }

    /// Run a turn where a lone Esc cancels it; other keys wait for the next prompt.
    pub(in crate::cli) fn watch<T>(&mut self, turn: impl FnOnce() -> T) -> T {
        let stdin = io::stdin();
        let Ok(saved) = tcgetattr(&stdin) else {
            return turn();
        };
        let mut keys = saved.clone();
        keys.local_flags
            .remove(LocalFlags::ICANON | LocalFlags::ECHO);
        keys.control_chars[SpecialCharacterIndices::VMIN as usize] = 1;
        keys.control_chars[SpecialCharacterIndices::VTIME as usize] = 0;
        if tcsetattr(&stdin, TCSANOW, &keys).is_err() {
            return turn();
        }
        *WATCHING.lock().unwrap_or_else(|e| e.into_inner()) = Some(saved.clone());
        let (stop, cancel) = (AtomicBool::new(false), &self.signals.cancel);
        let (result, typed) = std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut typed = Vec::new();
                let mut buf = [0; 1024];
                while !stop.load(Ordering::Acquire) {
                    if PAUSED.load(Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        continue;
                    }
                    let _held = WATCHING.lock().unwrap_or_else(|e| e.into_inner());
                    if !ready(&stdin, 50) {
                        continue;
                    }
                    match nix::unistd::read(&stdin, &mut buf) {
                        Ok(0) | Err(Errno::EAGAIN | Errno::EBADF | Errno::EIO) => break,
                        Ok(1) if buf[0] == 27 && !ready(&stdin, 30) => {
                            cancel.store(true, Ordering::SeqCst)
                        }
                        Ok(n) => typed.extend_from_slice(&buf[..n]),
                        Err(_) => {}
                    }
                }
                typed
            });
            let result = turn();
            stop.store(true, Ordering::Release);
            (result, reader.join().unwrap_or_default())
        });
        *WATCHING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        while tcsetattr(&stdin, TCSANOW, &saved) == Err(Errno::EINTR) {}
        self.pending.extend(typed);
        result
    }

    pub(in crate::cli) fn prompt(&mut self, prompt: Prompt) -> io::Result<Input> {
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
        let mut raw = saved.clone();
        cfmakeraw(&mut raw);
        tcsetattr(&stdin, TCSANOW, &raw)?;
        let mut term = Raw { tty: self, saved };
        term.write("\x1b[?2004h")?;
        edit(&mut term, prompt)
    }

    /// Pick one of `items` on a full-screen list; `None` when cancelled.
    pub(in crate::cli) fn select(
        &mut self,
        title: &str,
        items: &[String],
        current: Option<usize>,
    ) -> io::Result<Option<usize>> {
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
        let mut raw = saved.clone();
        cfmakeraw(&mut raw);
        tcsetattr(&stdin, TCSANOW, &raw)?;
        let mut term = Raw { tty: self, saved };
        select(&mut term, title, items, current)
    }
}

struct Raw<'a> {
    tty: &'a mut Tty,
    saved: Termios,
}

impl Drop for Raw<'_> {
    fn drop(&mut self) {
        while tcsetattr(io::stdin(), TCSANOW, &self.saved) == Err(Errno::EINTR) {}
        let _ = self.write("\x1b[?2004l");
    }
}

impl Terminal for Raw<'_> {
    fn byte(&mut self, escape_pending: bool) -> io::Result<ReadEvent> {
        let stdin = io::stdin();
        loop {
            let count = self.tty.signals.prompt_interrupts.load(Ordering::SeqCst);
            if self.tty.interrupts != count {
                self.tty.interrupts = self.tty.interrupts.wrapping_add(1);
                return Ok(ReadEvent::Interrupt);
            }
            if let Some(b) = self.tty.pending.pop_front() {
                return Ok(ReadEvent::Byte(b));
            }
            // Also wake for a SIGINT delivered from outside the raw terminal.
            let mut fds = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
            match poll(&mut fds, if escape_pending { 40u16 } else { 200 }) {
                Ok(0) if escape_pending => return Ok(ReadEvent::Escape),
                Ok(0) | Err(Errno::EINTR) => continue,
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
            let mut buf = [0; 1024];
            match nix::unistd::read(&stdin, &mut buf) {
                Ok(0) => return Ok(ReadEvent::Eof),
                Ok(n) => self.tty.pending.extend(&buf[..n]),
                Err(Errno::EINTR) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn width(&self) -> usize {
        terminal_width(&io::stdout())
    }

    fn height(&self) -> usize {
        terminal_size(&io::stdout()).1
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        self.tty.output.write_all(text.as_bytes())?;
        self.tty.output.flush()
    }
}
