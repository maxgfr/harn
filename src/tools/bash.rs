use super::{Tool, ToolCtx, ToolOutput, arg, kill_group, number, spec};
use crate::provider::ToolSpec;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read},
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
    matches!(name.as_str(), "SSH_AUTH_SOCK" | "GPG_TTY" | "TERM")
        || (!matches!(name.as_str(), "BASH_ENV" | "ENV")
            && ![
                "KEY",
                "TOKEN",
                "SECRET",
                "PASSWORD",
                "PASSWD",
                "CREDENTIAL",
                "AUTHORIZATION",
            ]
            .iter()
            .any(|s| name.contains(s)))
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
            if file.path().extension().is_some_and(|ext| ext == "txt")
                && file
                    .path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.parse::<u64>().is_ok())
                && file.file_type().is_ok_and(|t| t.is_file())
                && file
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|time| {
                        SystemTime::now()
                            .duration_since(time)
                            .is_ok_and(|age| age > Duration::from_secs(7 * 86400))
                    })
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

// Keep bounded output in memory, preserving UTF-8 characters across chunks.
fn preview(path: &Path) -> io::Result<String> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut file = file.take(len);
    let mut buf = [0; 8192];
    let mut pending = Vec::new();
    let mut first = String::new();
    let mut last = VecDeque::new();
    let mut count = 0;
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

fn run(args: &Value, ctx: &ToolCtx) -> Result<ToolOutput, String> {
    let command = arg(args, "command")?;
    let timeout = Duration::from_secs(number(args, "timeout_s", 120)?.clamp(1, 86400));
    let path = ctx.next_spool();
    crate::config::private_dir(&ctx.spool_dir).map_err(|e| e.to_string())?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| e.to_string())?;
    crate::config::private_file(&file).map_err(|e| e.to_string())?;
    let stderr = file.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new("bash");
    cmd.args(["-c", command])
        .current_dir(&ctx.cwd)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(stderr);
    if ctx.filter_env {
        cmd.env_clear()
            .envs(env::vars_os().filter(|(name, _)| keep_var(&name.to_string_lossy())));
    }
    if ctx.cancel.load(Ordering::Relaxed) {
        return Ok(ToolOutput::error("command cancelled"));
    }
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut interrupted = None;
    let status = loop {
        if ctx.cancel.load(Ordering::Relaxed) || start.elapsed() >= timeout {
            interrupted = Some(if ctx.cancel.load(Ordering::Relaxed) {
                "cancelled"
            } else {
                "timed out"
            });
            kill_group(child.id());
            let _ = child.kill();
            break child.wait().map_err(|e| e.to_string())?;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                kill_group(child.id());
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    let elapsed = start.elapsed();
    let mut content = preview(&path).map_err(|e| e.to_string())?;
    if let Some(reason) = interrupted {
        content.push_str(&format!("\n[harn] command {reason}"));
    }
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    content.push_str(&format!("\n[exit {code} · {:.1}s]", elapsed.as_secs_f64()));
    Ok(ToolOutput {
        content,
        is_error: !status.success() || interrupted.is_some(),
    })
}

impl Tool for Bash {
    fn spec(&self) -> ToolSpec {
        spec(
            "bash",
            "Run a shell command. Output is saved to a spool file.",
            json!({"command":{"type":"string"},"timeout_s":{"type":"integer"},"description":{"type":"string"}}),
            &["command", "description"],
        )
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        run(args, ctx).unwrap_or_else(ToolOutput::error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ctx(dir: &tempfile::TempDir) -> ToolCtx {
        let mut ctx = ToolCtx::new(dir.path().into(), Default::default());
        ctx.spool_dir = dir.path().join("spool");
        ctx
    }
    #[test]
    fn exit_and_truncate() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx(&dir);
        let r = Bash.run(
            &json!({"command":"printf hello; printf error >&2; exit 7"}),
            &ctx,
        );
        assert!(r.is_error);
        assert!(r.content.contains("helloerror\n[exit 7"));
        let r = Bash.run(&json!({"command":"printf '%050001d' 0"}), &ctx);
        assert!(!r.is_error);
        assert!(r.content.contains("truncated 10001 chars"));
        assert_eq!(
            fs::metadata(ctx.spool_dir.join("2.txt")).unwrap().len(),
            50001
        );
    }
    #[test]
    fn timeout_kills_group() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx(&dir);
        let r = Bash.run(
            &json!({"command":"(sleep 2; touch survived) & wait","timeout_s":1}),
            &ctx,
        );
        assert!(r.is_error);
        assert!(r.content.contains("timed out"));
        thread::sleep(Duration::from_millis(1200));
        assert!(!dir.path().join("survived").exists());
    }
    #[test]
    fn cancel_kills_command() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx(&dir);
        let cancel = ctx.cancel.clone();
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Relaxed);
        });
        let r = Bash.run(&json!({"command":"sleep 20"}), &ctx);
        trigger.join().unwrap();
        assert!(r.is_error);
        assert!(r.content.contains("cancelled"));
    }

    #[test]
    fn cleanup_removes_only_expired_spools() {
        use std::fs::FileTimes;
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("session");
        fs::create_dir(&nested).unwrap();
        let old = nested.join("1.txt");
        let fresh = nested.join("2.txt");
        let other = nested.join("keep.log");
        let time = SystemTime::now() - Duration::from_secs(8 * 86400);
        for path in [&old, &other] {
            File::create(path)
                .unwrap()
                .set_times(FileTimes::new().set_modified(time))
                .unwrap();
        }
        File::create(&fresh).unwrap();
        std::os::unix::fs::symlink(&other, nested.join("3.txt")).unwrap();
        cleanup_spools(dir.path());
        assert!(!old.exists());
        assert!(fresh.exists() && other.exists() && nested.join("3.txt").exists());
    }

    #[test]
    fn env_filter() {
        for name in [
            "API_KEY",
            "token",
            "MySecret",
            "PASSWORD",
            "PASSWD",
            "CREDENTIALS",
            "AUTHORIZATION",
            "BASH_ENV",
            "ENV",
        ] {
            assert!(!keep_var(name));
        }
        for name in ["PATH", "HOME", "SSH_AUTH_SOCK", "GPG_TTY", "TERM"] {
            assert!(keep_var(name));
        }
    }
}
