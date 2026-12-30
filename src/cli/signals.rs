//! Ctrl-C, and the signals that end harn: SIGTERM from a caller whose time is up,
//! SIGHUP from a closed terminal.
use super::{args::Result, editor};
use nix::{
    libc,
    sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction},
};
use std::{
    sync::{
        Arc, Mutex, Once, OnceLock,
        atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) struct Signals {
    pub cancel: Arc<AtomicBool>,
    active: AtomicBool,
    pub prompt_interrupts: AtomicUsize,
    pub last_idle: Mutex<Option<Instant>>,
}

/// The signals of the conversation, for the handler.
static CURRENT: OnceLock<Arc<Signals>> = OnceLock::new();
/// The signal that asked harn to end during a turn, or 0.
static ENDING: AtomicI32 = AtomicI32::new(0);

/// The exit code for a run that a signal ended, once its turn is closed.
pub(super) fn ended() -> Option<u8> {
    match ENDING.load(Ordering::SeqCst) {
        0 => None,
        signal => Some(128 + signal as u8),
    }
}

/// Whether the turn was asked to stop, for a question that blocks it.
pub(super) fn stopping() -> bool {
    CURRENT.get().is_some_and(|signals| {
        signals.active.load(Ordering::SeqCst) && signals.cancel.load(Ordering::SeqCst)
    })
}

/// Cancel a turn first: its command and its Claude run live in their own process
/// groups and would go on alone. With no turn, or when asked again, end at once.
extern "C" fn end(signal: libc::c_int) {
    // Only atomics and async-signal-safe calls from here on.
    if let Some(signals) = CURRENT.get()
        && signals.active.load(Ordering::SeqCst)
        && ENDING.swap(signal, Ordering::SeqCst) == 0
    {
        signals.cancel.store(true, Ordering::SeqCst);
        return;
    }
    editor::restore_terminal();
    // SAFETY: both calls are async-signal-safe. The signal is blocked until this
    // handler returns, then its default action ends the process.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// Handle the signals that end harn, except those the caller ignores (`nohup`).
pub(super) fn handle_ending() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| handle(&[Signal::SIGTERM, Signal::SIGHUP]));
}

/// Restore the terminal when Ctrl-C ends harn too, for a prompt outside a conversation.
pub(super) fn restore_when_interrupted() {
    editor::restore_when_ended();
    handle(&[Signal::SIGINT]);
}

fn handle(signals: &[Signal]) {
    let action = SigAction::new(
        SigHandler::Handler(end),
        SaFlags::SA_RESTART,
        SigSet::empty(),
    );
    let ignore = SigAction::new(SigHandler::SigIgn, SaFlags::empty(), SigSet::empty());
    for &signal in signals {
        // SAFETY: the handler only makes async-signal-safe calls.
        unsafe {
            if let Ok(old) = sigaction(signal, &action)
                && matches!(old.handler(), SigHandler::SigIgn)
            {
                let _ = sigaction(signal, &ignore);
            }
        }
    }
}

impl Signals {
    /// Signals with no handler, for pickers whose raw mode reads Ctrl-C as a key.
    pub fn detached() -> Arc<Self> {
        Arc::new(Self {
            cancel: Arc::new(AtomicBool::new(false)),
            active: AtomicBool::new(false),
            prompt_interrupts: AtomicUsize::new(0),
            last_idle: Mutex::new(None),
        })
    }

    pub fn install(interactive: bool, editor: bool) -> Result<Arc<Self>> {
        let signals = Self::detached();
        let handle = signals.clone();
        ctrlc::set_handler(move || {
            if !interactive || handle.active.load(Ordering::SeqCst) {
                handle.cancel.store(true, Ordering::SeqCst);
            } else if editor {
                handle.prompt_interrupts.fetch_add(1, Ordering::SeqCst);
            } else {
                let mut last = handle.last_idle.lock().unwrap();
                if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    std::process::exit(130);
                }
                *last = Some(Instant::now());
                handle.prompt_interrupts.fetch_add(1, Ordering::SeqCst);
                eprint!("\n› ");
            }
        })?;
        let _ = CURRENT.set(signals.clone());
        handle_ending();
        Ok(signals)
    }

    pub fn begin(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        *self.last_idle.lock().unwrap() = None;
        self.active.store(true, Ordering::SeqCst);
    }

    pub fn end(&self) -> bool {
        self.active.store(false, Ordering::SeqCst);
        self.cancel.swap(false, Ordering::SeqCst)
    }
}
