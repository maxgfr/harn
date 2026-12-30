use super::{Input, Prompt, ReadEvent, Terminal, edit, select};
use crate::cli::signals::{Signals, handle_ending};
use nix::{
    errno::Errno,
    libc,
    poll::{PollFd, PollFlags, poll},
    sys::termios::{
        InputFlags, LocalFlags, SetArg::TCSANOW, SpecialCharacterIndices, Termios, cfmakeraw,
        tcgetattr, tcsetattr,
    },
};
use std::{
    collections::VecDeque,
    io::{self, IsTerminal, Write},
    os::fd::{AsFd, AsRawFd},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicPtr, Ordering},
    },
};

/// Line settings to restore while a running turn watches the keyboard.
static WATCHING: Mutex<Option<Termios>> = Mutex::new(None);
/// Set while a prompt waits for the keyboard; the watcher yields instead of relocking.
static PAUSED: AtomicBool = AtomicBool::new(false);

/// The settings to put back when a signal ends harn, and whether a picker is open.
static ORIGINAL: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());
static PICKING: AtomicBool = AtomicBool::new(false);

/// Give the shell its terminal back when a signal ends harn. Async-signal-safe.
pub(in crate::cli) fn restore_terminal() {
    let saved = ORIGINAL.load(Ordering::SeqCst);
    if saved.is_null() {
        return;
    }
    let restore: &[u8] = if PICKING.load(Ordering::SeqCst) {
        b"\x1b[?1049l\x1b[?2004l\x1b[?25h"
    } else {
        b"\r\n\x1b[?2004l\x1b[?25h"
    };
    // SAFETY: both calls are async-signal-safe, and ORIGINAL is never freed once set.
    unsafe {
        libc::tcsetattr(0, libc::TCSANOW, saved);
        libc::write(1, restore.as_ptr().cast(), restore.len());
    }
}

/// Remember the terminal as it was, for `restore_terminal`.
pub(in crate::cli) fn restore_when_ended() {
    if ORIGINAL.load(Ordering::SeqCst).is_null()
        && let Ok(saved) = tcgetattr(io::stdin())
    {
        ORIGINAL.store(Box::into_raw(Box::new(saved.into())), Ordering::SeqCst);
        handle_ending();
    }
}

pub(in crate::cli) fn ready(fd: &impl AsFd, millis: u16) -> bool {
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
    /// Poll faster: the prompt waits for its file list.
    hurry: bool,
    output: Box<dyn Write>,
}

impl Tty {
    pub(in crate::cli) fn new(signals: Arc<Signals>) -> io::Result<Self> {
        let interrupts = signals.prompt_interrupts.load(Ordering::SeqCst);
        restore_when_ended();
        Ok(Self {
            signals,
            interrupts,
            pending: VecDeque::new(),
            hurry: false,
            output: if io::stderr().is_terminal() {
                Box::new(io::stderr())
            } else {
                // Keep editor redraws on the terminal when diagnostics are redirected.
                let path = nix::unistd::ttyname(io::stdout())?;
                Box::new(std::fs::OpenOptions::new().write(true).open(path)?)
            },
        })
    }

    /// Run `turn` while reading keys: a lone Esc cancels it. With `steer`, typed
    /// lines go to the queue on Enter; otherwise keys wait for the next prompt.
    pub(in crate::cli) fn watch<T>(
        &mut self,
        steer: Option<&std::sync::Mutex<Vec<String>>>,
        turn: impl FnOnce() -> T,
    ) -> T {
        let stdin = io::stdin();
        let Ok(saved) = tcgetattr(&stdin) else {
            return turn();
        };
        let mut keys = saved.clone();
        keys.local_flags
            .remove(LocalFlags::ICANON | LocalFlags::ECHO);
        // Enter stays a carriage return: a line feed is Ctrl-J at the next prompt.
        keys.input_flags.remove(InputFlags::ICRNL);
        keys.control_chars[SpecialCharacterIndices::VMIN as usize] = 1;
        keys.control_chars[SpecialCharacterIndices::VTIME as usize] = 0;
        if tcsetattr(&stdin, TCSANOW, &keys).is_err() {
            return turn();
        }
        *WATCHING.lock().unwrap_or_else(|e| e.into_inner()) = Some(saved.clone());
        if steer.is_some() {
            super::super::ui::steering(true);
        }
        let (stop, cancel) = (AtomicBool::new(false), &self.signals.cancel);
        let (result, typed) = std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut typed = Vec::new();
                let mut line = Steer::default();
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
                        Ok(n) => match steer {
                            Some(queue) => line.keys(&buf[..n], queue),
                            None => typed.extend_from_slice(&buf[..n]),
                        },
                        Err(_) => {}
                    }
                }
                // An unsent line becomes the start of the next prompt, on its own line
                // after those the model did not read.
                if !line.text.is_empty()
                    && steer.is_some_and(|queue| {
                        !queue.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
                    })
                {
                    typed.push(b'\n');
                }
                typed.extend_from_slice(line.text.as_bytes());
                typed
            });
            let result = turn();
            stop.store(true, Ordering::Release);
            (result, reader.join().unwrap_or_default())
        });
        if steer.is_some() {
            super::super::ui::steering(false);
            super::super::ui::set_typing(None);
        }
        *WATCHING.lock().unwrap_or_else(|e| e.into_inner()) = None;
        while tcsetattr(&stdin, TCSANOW, &saved) == Err(Errno::EINTR) {}
        self.pending.extend(typed);
        result
    }

    /// Read what was typed while no prompt was open: there Enter sends a line feed.
    fn typed_ahead(&mut self) {
        let stdin = io::stdin();
        let mut buf = [0; 1024];
        while ready(&stdin, 0) {
            match nix::unistd::read(&stdin, &mut buf) {
                Ok(0) => {
                    self.pending.push_back(4);
                    break;
                }
                Ok(n) => self.pending.extend(
                    buf[..n]
                        .iter()
                        .map(|b| if *b == b'\n' { b'\r' } else { *b }),
                ),
                Err(_) => break,
            }
        }
    }

    pub(in crate::cli) fn prompt(&mut self, prompt: Prompt) -> io::Result<Input> {
        self.typed_ahead();
        self.hurry = false;
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
        let mut raw = saved.clone();
        cfmakeraw(&mut raw);
        tcsetattr(&stdin, TCSANOW, &raw)?;
        // Once more for keys that arrived before the switch, or an unfinished line.
        self.typed_ahead();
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
        PICKING.store(true, Ordering::SeqCst);
        let picked = select(&mut term, title, items, current);
        PICKING.store(false, Ordering::SeqCst);
        picked
    }
}

/// The line typed during a turn.
#[derive(Default)]
pub(super) struct Steer {
    pub(super) text: String,
    partial: Vec<u8>,
    escape: Escape,
}

/// Where an escape sequence (an arrow, a function key) stands, from one read to the next.
#[derive(Default, PartialEq)]
enum Escape {
    #[default]
    None,
    /// After Esc itself.
    Started,
    /// Until its final byte.
    Sequence,
}

impl Escape {
    /// Whether this byte belongs to a sequence: those have no meaning during a turn.
    fn takes(&mut self, b: u8) -> bool {
        let (next, taken) = match (&self, b) {
            (_, 0x1b) => (Self::Started, true),
            (Self::Started, b'[' | b'O') => (Self::Sequence, true),
            (Self::Sequence, 0x20..=0x3f) => (Self::Sequence, true),
            // One more byte ends a sequence, or is the key pressed with Alt.
            (Self::Started | Self::Sequence, 0x20..=0x7e) => (Self::None, true),
            _ => (Self::None, false),
        };
        *self = next;
        taken
    }
}

impl Steer {
    /// Edit the line with one read's bytes; Enter queues it for the model.
    pub(super) fn keys(&mut self, bytes: &[u8], queue: &std::sync::Mutex<Vec<String>>) {
        for &b in bytes {
            if self.escape.takes(b) {
                continue;
            }
            match b {
                b'\r' | b'\n' => {
                    let line = std::mem::take(&mut self.text);
                    if !line.trim().is_empty() {
                        queue
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(line.trim().to_owned());
                        super::super::ui::set_typing(Some(
                            "↳ sent; the model reads it next".into(),
                        ));
                    }
                    continue;
                }
                0x7f | 0x08 => {
                    self.partial.clear();
                    self.text.pop();
                }
                0x15 => self.text.clear(),
                0..0x20 => {}
                _ => {
                    self.partial.push(b);
                    match std::str::from_utf8(&self.partial) {
                        Ok(s) => {
                            self.text.push_str(s);
                            self.partial.clear();
                        }
                        Err(e) if e.error_len().is_some() => self.partial.clear(),
                        Err(_) => {}
                    }
                }
            }
            let shown = (!self.text.is_empty()).then(|| format!("› {}", self.text));
            super::super::ui::set_typing(shown);
        }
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
            let wait = match (escape_pending, self.tty.hurry) {
                (true, _) => 40u16,
                (_, true) => 10,
                _ => 200,
            };
            match poll(&mut fds, wait) {
                Ok(0) if escape_pending => return Ok(ReadEvent::Escape),
                Ok(0) => return Ok(ReadEvent::Idle),
                Err(Errno::EINTR) => continue,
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

    fn hurry(&mut self, on: bool) {
        self.tty.hurry = on;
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

#[cfg(test)]
mod tests {
    use super::Steer;
    use std::sync::Mutex;

    #[test]
    fn steering_lines_edit_and_queue_on_enter() {
        let queue = Mutex::new(Vec::new());
        let mut line = Steer::default();
        line.keys(b"chekc", &queue);
        line.keys(b"\x7f\x7fck", &queue);
        // Arrow keys and other escape sequences are ignored.
        line.keys(b"\x1b[A", &queue);
        line.keys(b" tests\r", &queue);
        assert_eq!(*queue.lock().unwrap(), ["check tests"]);
        // UTF-8 split across reads; Ctrl-U clears; blank lines are not sent.
        line.keys(b"drop\x15", &queue);
        line.keys(b"  \r", &queue);
        assert_eq!(line.text, "");
        line.keys(b"caf\xc3", &queue);
        line.keys(b"\xa9", &queue);
        assert_eq!(line.text, "café");
        assert_eq!(queue.lock().unwrap().len(), 1);
    }

    #[test]
    fn steering_keeps_the_text_around_an_escape_sequence() {
        // Together in one read, or split anywhere across two.
        for keys in [&b"\x1b[Acheck tests\r"[..], b"check\x1b[1;5D\x1bOP tests\r"] {
            for at in 0..keys.len() {
                let queue = Mutex::new(Vec::new());
                let mut line = Steer::default();
                line.keys(&keys[..at], &queue);
                line.keys(&keys[at..], &queue);
                assert_eq!(*queue.lock().unwrap(), ["check tests"]);
            }
        }
    }
}
