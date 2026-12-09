//! Synchronous native lifecycle hooks. Handlers retain the protocol of their source.
mod config;
mod decision;
pub(crate) mod projection;
mod runner;
pub mod trust;
pub use config::{
    Dialect, Event, Handler, HookConfig, HookGroup, HookHandler, Hooks, Import, OnFailure,
};
pub(crate) use decision::{HookSession, Outcome, ToolEvent};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};
const LIMIT: usize = 1 << 20;
const CONTEXT_LIMIT: usize = 32 << 10;

pub(crate) fn read_config(path: &Path) -> io::Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)?;
    read_bytes(f)
}

// Pin both components below HOME. A settings symlink must never redirect
// opt-in hook discovery to a credential file or a different settings source.
fn claude_settings() -> io::Result<Vec<u8>> {
    use nix::{
        fcntl::{OFlag, openat},
        sys::stat::Mode,
    };
    let home = fs::File::open(crate::config::home_dir()?)?;
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
    let dir = openat(&home, ".claude", flags | OFlag::O_DIRECTORY, Mode::empty())?;
    read_bytes(openat(&dir, "settings.json", flags, Mode::empty())?.into())
}
fn read_bytes(f: fs::File) -> io::Result<Vec<u8>> {
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("expected regular configuration file"));
    }
    let mut bytes = vec![];
    f.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(io::Error::other("configuration exceeds 1 MiB"));
    }
    Ok(bytes)
}
