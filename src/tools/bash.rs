use super::{Tool, ToolCtx, ToolOutput, arg, end_group, kill_group, number, spec};
use crate::{config::LockedFile, provider::ToolSpec};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{
        fs::OpenOptionsExt,
        process::{CommandExt, ExitStatusExt},
    },
    path::Path,
    process::{Command, Stdio},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant, SystemTime},
};

pub struct Bash;

fn keep_var(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    if name == "SSH_AUTH_SOCK" {
        return true;
    }
    if [
        "KEY",
        "TOKEN",
        "SECRET",
        "CREDENTIAL",
        "AUTH",
        "PASS",
        "PRIVATE",
        "COOKIE",
        "SESSION",
    ]
    .iter()
    .any(|part| name.contains(part))
    {
        return false;
    }
    name.starts_with("LC_")
        || matches!(
            name.as_str(),
            "PATH"
                | "HOME"
                | "USER"
                | "LOGNAME"
                | "SHELL"
                | "TERM"
                | "LANG"
                | "TMPDIR"
                | "TMP"
                | "TEMP"
                | "GPG_TTY"
                | "EDITOR"
                | "VISUAL"
                | "PWD"
                | "CARGO_HOME"
                | "RUSTUP_HOME"
                | "GOPATH"
                | "NVM_DIR"
                | "NO_COLOR"
                | "COLORTERM"
                | "TZ"
        )
}

/// Whether the name is one that harn gives to the output of a call.
fn is_spool(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "txt")
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.parse::<u64>().is_ok())
}

fn expired(meta: io::Result<fs::Metadata>) -> bool {
    meta.and_then(|m| m.modified()).is_ok_and(|time| {
        SystemTime::now()
            .duration_since(time)
            .is_ok_and(|age| age > Duration::from_secs(7 * 86400))
    })
}

/// Remove expired bash output, without following symlinks or touching other files.
pub fn cleanup_spools(root: &Path) {
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(dirs) = fs::read_dir(root) else { return };
    for dir in dirs
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
    {
        let path = dir.path();
        let Ok(files) = fs::read_dir(&path) else {
            continue;
        };
        for file in files.flatten() {
            if is_spool(&file.path())
                && file.file_type().is_ok_and(|t| t.is_file())
                && expired(file.metadata())
            {
                let _ = fs::remove_file(file.path());
            }
        }
        // Every run has a directory of its own. Only an empty one goes, once as old.
        if expired(dir.metadata()) {
            let _ = fs::remove_dir(&path);
        }
    }
}

// Keep bounded output in memory, preserving UTF-8 characters across chunks.
fn preview(file: &mut File, path: &Path) -> io::Result<String> {
    file.rewind()?;
    let len = file.metadata()?.len();
    if len > 160_000 {
        let mut sample = vec![0; 80_000];
        file.read_exact(&mut sample)?;
        let head: String = String::from_utf8_lossy(&sample)
            .chars()
            .take(20_000)
            .collect();
        file.seek(SeekFrom::End(-80_000))?;
        file.read_exact(&mut sample)?;
        let tail: Vec<_> = String::from_utf8_lossy(&sample)
            .chars()
            .rev()
            .take(20_000)
            .collect();
        return Ok(format!(
            "{head}\n…[truncated; captured output: {}]…\n{}",
            path.display(),
            tail.into_iter().rev().collect::<String>()
        ));
    }
    let mut file = file.take(len);
    let mut buf = [0; 8192];
    let mut pending = Vec::new();
    let mut first = String::new();
    let mut last = VecDeque::new();
    let mut count = 0usize;
    loop {
        let n = file.read(&mut buf)?;
        pending.extend_from_slice(&buf[..n]);
        let mut at = 0;
        while at < pending.len() {
            let (valid, skip, replacement) = match std::str::from_utf8(&pending[at..]) {
                Ok(s) => (s, 0, false),
                Err(e) => {
                    let valid =
                        std::str::from_utf8(&pending[at..at + e.valid_up_to()]).unwrap_or("");
                    (
                        valid,
                        e.error_len().unwrap_or(if n == 0 {
                            pending.len() - at - valid.len()
                        } else {
                            0
                        }),
                        e.error_len().is_some() || n == 0,
                    )
                }
            };
            for c in valid.chars().chain(replacement.then_some('\u{fffd}')) {
                count += 1;
                if count <= 20_000 {
                    first.push(c);
                } else {
                    if last.len() == 20_000 {
                        last.pop_front();
                    }
                    last.push_back(c);
                }
            }
            at += valid.len() + skip;
            if skip == 0 {
                break;
            }
        }
        pending.drain(..at);
        if n == 0 {
            break;
        }
    }
    if count > 40_000 {
        first.push_str(&format!(
            "\n…[truncated {} chars, full output: {}]…\n",
            count - 40_000,
            path.display()
        ));
    }
    first.extend(last);
    Ok(first)
}

/// Keep the first and last `half` characters, including after hook screening.
pub(crate) fn limit_preview(content: &mut String, half: usize) {
    if content.len() > half.saturating_mul(2)
        && let Some((head, _)) = content.char_indices().nth(half)
        && let Some((tail, _)) = content.char_indices().nth_back(half - 1)
        && tail > head
    {
        content.replace_range(head..tail, "\n…[truncated]…\n");
    }
}

const CALL_LIMIT: u64 = 50 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 512 * 1024 * 1024;

// Reserve space under a directory lock. An active writer counts as a full call
// until it closes its locked file, including when a process exits unexpectedly.
// When the outputs of all sessions leave no room for a full call, the oldest go.
fn reserve(path: &Path, sandbox: Option<&crate::sandbox::Policy>) -> io::Result<(LockedFile, u64)> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid spool path"))?;
    let directory = if let Some(policy) = sandbox {
        policy.spool_handle(dir)?
    } else {
        crate::config::private_dir(dir)?;
        File::open(dir)?
    };
    let managed_root = crate::config::harn_home().ok().map(|p| p.join("tmp"));
    let shared = managed_root
        .as_deref()
        .is_some_and(|root| dir.parent() == Some(root));
    let root = if shared { dir.parent().unwrap() } else { dir };
    let guard = File::open(root)?;
    guard.lock()?;
    let dirs = if shared {
        fs::read_dir(root)?
            .filter_map(|entry| match entry {
                Ok(dir) if dir.file_type().is_ok_and(|t| t.is_dir()) => Some(Ok(dir.path())),
                Err(e) => Some(Err(e)),
                _ => None,
            })
            .collect::<io::Result<Vec<_>>>()?
    } else {
        vec![dir.to_owned()]
    };
    let mut used = 0u64;
    let mut finished = Vec::new();
    for dir in dirs {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() || entry.path().extension().is_none_or(|x| x != "txt")
            {
                continue;
            }
            let file = match OpenOptions::new()
                .read(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(entry.path())
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            used = used.saturating_add(if file.try_lock_shared().is_ok() {
                let meta = file.metadata()?;
                if shared && is_spool(&entry.path()) {
                    finished.push((meta.modified()?, entry.path(), meta.len()));
                }
                meta.len()
            } else {
                CALL_LIMIT
            });
        }
    }
    if used > TOTAL_LIMIT - CALL_LIMIT {
        finished.sort();
        for (_, path, len) in finished {
            if used <= TOTAL_LIMIT - CALL_LIMIT {
                break;
            }
            if fs::remove_file(path).is_ok() {
                used -= len;
            }
        }
    }
    let limit = TOTAL_LIMIT.saturating_sub(used).min(CALL_LIMIT);
    if limit == 0 {
        return Err(io::Error::other("bash spool quota reached"));
    }
    use nix::{
        fcntl::{OFlag, openat},
        sys::stat::Mode,
    };
    let filename = path
        .file_name()
        .ok_or_else(|| io::Error::other("invalid spool filename"))?;
    let file = File::from(openat(
        &directory,
        filename,
        OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC,
        Mode::from_bits_truncate(0o600),
    )?);
    file.lock()?;
    Ok((LockedFile(file), limit))
}

/// Shows output as it is read.
struct Echoed<'a, R>(R, Option<&'a super::Echo>);

impl<R: Read> Read for Echoed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        if let Some(echo) = self.1 {
            echo.lock().unwrap_or_else(|e| e.into_inner())(&buf[..n]);
        }
        Ok(n)
    }
}

fn capture(
    reader: &mut impl Read,
    file: &mut (impl Write + ?Sized),
    left: &mut u64,
    truncated: &mut bool,
) -> io::Result<usize> {
    let mut chunk = [0; 32 * 1024];
    match reader.read(&mut chunk) {
        Ok(n) => {
            let keep = (n as u64).min(*left) as usize;
            file.write_all(&chunk[..keep])?;
            *left -= keep as u64;
            *truncated |= keep < n;
            Ok(n)
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(0)
        }
        Err(e) => Err(e),
    }
}

fn run(args: &Value, ctx: &ToolCtx) -> Result<ToolOutput, String> {
    let command = arg(args, "command")?;
    let timeout = Duration::from_secs(number(args, "timeout_s", 120)?.clamp(1, 86400));
    if !ctx.spool_dir.is_absolute() {
        return Err("bash requires an absolute spool directory".into());
    }
    let path = ctx.next_spool();
    let mut private = Vec::new();
    let (mut spool, mut left) = if ctx.screen_output {
        (None, 1024 * 1024)
    } else {
        let (file, limit) = reserve(&path, ctx.sandbox.as_ref()).map_err(|e| e.to_string())?;
        (Some(file), limit)
    };
    let sink: &mut dyn Write = match spool.as_mut() {
        Some(file) => &mut file.0,
        None => &mut private,
    };
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    nix::fcntl::fcntl(
        &reader,
        nix::fcntl::FcntlArg::F_SETFL(nix::fcntl::OFlag::O_NONBLOCK),
    )
    .map_err(|e| e.to_string())?;
    let mut reader = Echoed(reader, ctx.echo.as_ref());
    let stderr = writer.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = match &ctx.sandbox {
        Some(policy) => policy.command("bash").map_err(|e| e.to_string())?,
        None => Command::new("bash"),
    };
    cmd.args([if ctx.freehand { "-lc" } else { "-c" }, command])
        .current_dir(&ctx.cwd)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(stderr);
    if ctx.filter_env {
        cmd.env_clear().envs(env::vars_os().filter(|(name, _)| {
            keep_var(&name.to_string_lossy())
                && !ctx.credential_vars.iter().any(|v| name.eq(v.as_str()))
        }));
    }
    // It names the server this run follows, not one for what the command starts.
    cmd.env_remove("HARN_PARENT");
    cmd.envs(ctx.extra_env.iter().map(|(name, value)| (name, value)));
    if ctx.cancel.load(Ordering::Relaxed) {
        return Ok(ToolOutput::error("command cancelled"));
    }
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut interrupted = None;
    drop(cmd);
    let mut truncated = false;
    let status = loop {
        if ctx.cancel.load(Ordering::Relaxed) || start.elapsed() >= timeout {
            interrupted = Some(if ctx.cancel.load(Ordering::Relaxed) {
                "cancelled"
            } else {
                "timed out"
            });
            end_group(&mut child);
            break child.wait().map_err(|e| e.to_string())?;
        }
        let n = match capture(&mut reader, sink, &mut left, &mut truncated) {
            Ok(n) => n,
            Err(e) => {
                kill_group(child.id());
                let _ = child.wait();
                return Err(e.to_string());
            }
        };
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if n == 0 => thread::sleep(Duration::from_millis(5)),
            Ok(None) => {}
            Err(e) => {
                kill_group(child.id());
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    if !ctx.freehand {
        kill_group(child.id());
    }
    // Drain bytes already in the pipe. An escaped descendant cannot prolong capture.
    for _ in 0..128 {
        if capture(&mut reader, sink, &mut left, &mut truncated).map_err(|e| e.to_string())? == 0 {
            break;
        }
    }
    let elapsed = start.elapsed();
    let mut content = if let Some(mut file) = spool {
        preview(&mut file.0, &path).map_err(|e| e.to_string())?
    } else {
        String::from_utf8_lossy(&private).into_owned()
    };
    if truncated {
        content.push_str("\n[harn] spool limit reached; additional output discarded");
    }
    if let Some(reason) = interrupted {
        content.push_str(&format!("\n[harn] command {reason}"));
    }
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    let suffix = format!("\n[exit {code} · {:.1}s]", elapsed.as_secs_f64());
    let metadata = if ctx.screen_output {
        let mut combined = content.clone();
        limit_preview(&mut content, 20_000);
        combined.push_str(&suffix);
        Some(
            json!({"stdout":combined,"interrupted":interrupted.is_some(),"incomplete":truncated,"status":suffix}),
        )
    } else {
        None
    };
    content.push_str(&suffix);
    Ok(ToolOutput {
        content,
        metadata,
        is_error: !status.success() || interrupted.is_some(),
    })
}

impl Tool for Bash {
    fn spec(&self) -> ToolSpec {
        spec(
            "bash",
            "Run a shell command and return its combined stdout and stderr.",
            json!({"command":{"type":"string"},"timeout_s":{"type":"integer"},"description":{"type":"string"}}),
            &["command", "description"],
        )
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        run(args, ctx).unwrap_or_else(ToolOutput::error)
    }
}

#[cfg(test)]
mod tests;
