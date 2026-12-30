use super::{ProviderError, error};
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    os::fd::AsFd,
    process::Child,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn nonblocking(fd: impl AsFd) -> Result<(), ProviderError> {
    use nix::fcntl::{FcntlArg, OFlag, fcntl};
    let flags = fcntl(&fd, FcntlArg::F_GETFL).map_err(|_| error("cannot inspect child pipe"))?;
    fcntl(
        &fd,
        FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
    )
    .map_err(|_| error("cannot configure child pipe"))?;
    Ok(())
}

fn ready(result: io::Result<usize>) -> Result<Option<usize>, ProviderError> {
    match result {
        Ok(n) => Ok(Some(n)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(None)
        }
        Err(_) => Err(error("claude pipe I/O failed")),
    }
}

/// Longest silence while Claude works. It reports on a running tool every 30 seconds.
const SILENCE: Duration = Duration::from_secs(300);
/// Longest silence after an answer: Claude stays, without a word, until the work it
/// left in the background ends, and enforces its own limits on that work.
const BACKGROUND: Duration = Duration::from_secs(3 * 60 * 60);

pub(super) fn run(
    child: &mut Child,
    prompt: &str,
    cancel: &AtomicBool,
    mut event: impl FnMut(&Value) -> Result<bool, ProviderError>,
) -> Result<Vec<u8>, ProviderError> {
    let mut input = child.stdin.take();
    let mut output = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    nonblocking(input.as_ref().expect("piped stdin"))?;
    nonblocking(&output)?;
    nonblocking(&stderr)?;
    let mut pending = prompt.as_bytes();
    let mut tail = Vec::new();
    let mut line = Vec::new();
    let mut total = 0usize;
    let mut records = 0usize;
    let mut last = Instant::now();
    let mut answered = false;
    let mut exit = None;
    let mut chunk = [0; 16384];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(tail);
        }
        if last.elapsed() > if answered { BACKGROUND } else { SILENCE } {
            return Err(error("claude CLI idle timeout"));
        }
        let exited = child
            .try_wait()
            .map_err(|_| error("could not wait for claude"))?
            .is_some();
        let mut progress = false;
        if let Some(stdin) = &mut input {
            if let Some(n) = ready(stdin.write(pending))? {
                pending = &pending[n..];
                progress |= n > 0;
            }
            if pending.is_empty() {
                input = None;
            }
        }
        let diagnostic = ready(stderr.read(&mut chunk))?;
        if let Some(n) = diagnostic.filter(|n| *n > 0) {
            tail.extend_from_slice(&chunk[..n]);
            tail.drain(..tail.len().saturating_sub(4096));
            progress = true;
        }
        let read = ready(output.read(&mut chunk))?;
        if let Some(n) = read.filter(|n| *n > 0) {
            progress = true;
            for part in chunk[..n].split_inclusive(|&b| b == b'\n') {
                if line.len() + part.len() > 8 * 1024 * 1024 {
                    return Err(error("claude record exceeds 8 MiB"));
                }
                line.extend_from_slice(part);
                if line.ends_with(b"\n") {
                    if !line.iter().all(u8::is_ascii_whitespace) {
                        records += 1;
                        total += line.len();
                        if total > 128 * 1024 * 1024 {
                            return Err(error("claude response exceeds 128 MiB"));
                        }
                        if records > 1_000_000 {
                            return Err(error("too many claude response records"));
                        }
                        let v: Value = serde_json::from_slice(&line)
                            .map_err(|_| error("invalid claude stream-json event"))?;
                        // The limits are for one message. A run has any number of them.
                        if v["type"] != "stream_event" {
                            (total, records) = (0, 0);
                        }
                        answered = event(&v)?;
                    }
                    line.clear();
                }
            }
        }
        // Nothing more can come once the output is closed, even from a live process.
        if read == Some(0) {
            exit.get_or_insert_with(Instant::now);
        }
        if exited {
            if !progress {
                if !line.is_empty() {
                    return Err(error("unterminated claude record"));
                }
                return Ok(tail);
            }
            exit.get_or_insert_with(Instant::now);
        }
        // Something the CLI started may hold its pipes open.
        if exit.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            return Err(error("claude CLI did not finish promptly"));
        }
        if progress {
            last = Instant::now();
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
