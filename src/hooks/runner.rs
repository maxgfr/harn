use super::{CONTEXT_LIMIT, Handler, LIMIT};
use crate::config::{harn_home, home_dir};
use nix::{
    fcntl::{FcntlArg, OFlag, fcntl},
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::AsFd,
        unix::{fs::MetadataExt, process::CommandExt},
    },
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Environment<'a> {
    pub root: &'a Path,
    pub cwd: &'a Path,
    pub session: &'a str,
    pub credentials: &'a [String],
    pub hooks: &'a super::Hooks,
    pub cancel: &'a AtomicBool,
}

fn trusted_dir(path: &Path, root: &Path, cwd: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    if path.starts_with(root) || path.starts_with(cwd) || !path.is_dir() {
        return false;
    }
    // A PATH component and its parents must be controlled by root or the invoking user.
    let uid = unsafe { nix::libc::geteuid() };
    path.ancestors().all(|p| {
        fs::metadata(p).is_ok_and(|m| (m.uid() == 0 || m.uid() == uid) && m.mode() & 0o022 == 0)
    })
}
fn environment(command: &mut Command, h: &Handler, envs: &Environment<'_>) -> io::Result<()> {
    command.env_clear();
    let home = home_dir()?;
    command.env("HOME", &home);
    let path = env::var_os("PATH").unwrap_or_default();
    let paths = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| trusted_dir(p, envs.root, envs.cwd));
    let path = env::join_paths(paths).map_err(io::Error::other)?;
    // An empty PATH lets the shell resolve executables in the working directory.
    command.env(
        "PATH",
        if path.is_empty() {
            "/dev/null".as_ref()
        } else {
            path.as_os_str()
        },
    );
    let tmp = env::temp_dir();
    if tmp.is_absolute() && tmp.is_dir() {
        command.env("TMPDIR", tmp);
    }
    for (name, value) in env::vars_os() {
        let (Some(k), Some(v)) = (name.to_str(), value.to_str()) else {
            continue;
        };
        if (k == "LANG"
            || k.strip_prefix("LC_")
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')))
            && v.len() <= 128
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
        {
            command.env(k, v);
        }
    }
    command
        .env("HARN_PROJECT_DIR", envs.root)
        .env("CLAUDE_PROJECT_DIR", envs.root)
        .env("HARN_SESSION_ID", envs.session)
        .env("HARN_HOOK_EVENT", format!("{:?}", h.event))
        .env("HARN_HOME", harn_home()?);
    if env::var_os("CODEX_HOME").is_some() || h.dialect == super::Dialect::Codex {
        command.env("CODEX_HOME", super::config::codex_home()?);
    }
    for k in envs.credentials.iter().chain(&envs.hooks.credential_vars) {
        command.env_remove(k);
    }
    Ok(())
}

pub(super) enum Failure {
    Ordinary(&'static str),
    ProjectTrust(io::Error),
    Overflow,
}
impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Self::Ordinary("hook pipe or process failure")
    }
}
pub(super) struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

fn nonblocking(f: &impl AsFd) -> io::Result<()> {
    fcntl(f, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))?;
    Ok(())
}
fn drain(r: &mut impl Read, out: &mut Vec<u8>, limit: usize) -> Result<(bool, bool), Failure> {
    let mut buf = [0; 16384];
    match r.read(&mut buf) {
        Ok(0) => Ok((true, false)),
        Ok(n) if n <= limit - out.len() => {
            out.extend_from_slice(&buf[..n]);
            Ok((false, true))
        }
        Ok(_) => Err(Failure::Overflow),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok((false, false))
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn run(
    h: &Handler,
    envs: &Environment<'_>,
    data: &[u8],
    deadline: Instant,
) -> Result<Output, Failure> {
    if data.len() > LIMIT {
        return Err(Failure::Overflow);
    }
    if envs.cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Err(Failure::Ordinary("hook cancelled or timed out"));
    }
    let mut cmd = Command::new("/bin/sh");
    environment(&mut cmd, h, envs)?;
    cmd.args(["-c", &h.command])
        .current_dir(envs.cwd)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // std's internal exec-error pipe must survive pre_exec. CLOEXEC preserves it until exec.
    // Cover descriptors opened by other threads between configuration and fork.
    // These are raw, async-signal-safe syscalls in the child before exec.
    let max_fd = unsafe { nix::libc::getdtablesize() };
    if max_fd < 3 {
        return Err(Failure::Ordinary("cannot determine hook descriptor limit"));
    }
    unsafe {
        cmd.pre_exec(move || {
            use nix::libc;
            #[cfg(target_os = "linux")]
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) == 0
            {
                return Ok(());
            }
            for fd in 3..max_fd {
                if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(libc::EBADF) {
                        return Err(err);
                    }
                }
            }
            Ok(())
        });
    }
    if h.project {
        envs.hooks.check_trust().map_err(Failure::ProjectTrust)?;
    }
    if envs.cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Err(Failure::Ordinary("hook cancelled or timed out"));
    }
    let mut child = cmd.spawn()?;
    let result = (|| {
        let mut stdin = child.stdin.take();
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        nonblocking(stdin.as_ref().unwrap())?;
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        let mut input = data;
        let (mut out, mut err) = (vec![], vec![]);
        let mut exited = None;
        loop {
            if exited.is_none()
                && let Some(status) = child.try_wait()?
            {
                exited = Some((status, Instant::now()));
                stdin = None;
            }
            if envs.cancel.load(Ordering::Acquire)
                || (exited.is_none() && Instant::now() >= deadline)
            {
                return Err(Failure::Ordinary("hook cancelled or timed out"));
            }
            let mut progress = false;
            if let Some(w) = &mut stdin {
                match w.write(input) {
                    Ok(n) => {
                        input = &input[n..];
                        progress = n > 0;
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                        ) => {}
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => stdin = None,
                    Err(e) => return Err(e.into()),
                }
                if input.is_empty() {
                    stdin = None;
                }
            }
            let (o, p) = drain(&mut stdout, &mut out, LIMIT)?;
            let (e, q) = drain(&mut stderr, &mut err, CONTEXT_LIMIT)?;
            if let Some((s, when)) = exited
                && ((o && e)
                    || when.elapsed() >= Duration::from_millis(200)
                    || Instant::now() >= deadline)
            {
                return Ok(Output {
                    code: s.code(),
                    stdout: if s.success() {
                        String::from_utf8(out)
                            .map_err(|_| Failure::Ordinary("invalid hook stdout encoding"))?
                    } else {
                        String::new()
                    },
                    stderr: String::from_utf8_lossy(&err).into_owned(),
                });
            }
            if !(progress || p || q) {
                thread::sleep(Duration::from_millis(2));
            }
        }
    })();
    let pg = Pid::from_raw(child.id() as i32);
    if result.is_err() {
        let _ = killpg(pg, Signal::SIGTERM);
        thread::sleep(Duration::from_millis(250));
    }
    let _ = killpg(pg, Signal::SIGKILL);
    let _ = child.wait();
    result
}
