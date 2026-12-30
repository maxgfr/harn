mod atomic;
pub mod bash;
pub mod edit;
pub mod read;
pub mod write;

use crate::{config, provider::ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// Terminate the process group created for a child, without relying on an external kill utility.
pub(crate) fn kill_group(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        let _ = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
}

/// Ask a command to end, so that it can end what it started in groups of its own: a
/// helper run its command, the Claude CLI its shells. Then make it end.
pub(crate) fn end_group(child: &mut std::process::Child) {
    use nix::{
        sys::signal::{Signal, killpg},
        unistd::Pid,
    };
    use std::time::{Duration, Instant};
    // A helper needs time to make its own command end, so each level waits longer
    // than the one it started. Helpers are two levels deep at most.
    let depth = std::env::var("HARN_DEPTH")
        .ok()
        .and_then(|d| d.parse().ok());
    let grace = Duration::from_millis(1500 - 500 * depth.unwrap_or(0).min(2));
    let start = Instant::now();
    if let Ok(pid) = i32::try_from(child.id()).map(Pid::from_raw) {
        let _ = killpg(pid, Signal::SIGTERM);
        while start.elapsed() < grace {
            // Without its first process, reaped here, an empty group no longer exists.
            let _ = child.try_wait();
            if killpg(pid, None).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    kill_group(child.id());
    let _ = child.kill();
}

pub trait Tool {
    /// Opt a thread-safe implementation of the read tool into parallel read batches.
    fn concurrent_read(&self) -> Option<&(dyn Tool + Sync)> {
        None
    }
    fn spec(&self) -> ToolSpec;
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
    /// Optional execution facts used to construct the hook-facing result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            metadata: None,
        }
    }
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: format!("[harn] {}", content.into()),
            is_error: true,
            metadata: None,
        }
    }
}

pub type Echo = std::sync::Mutex<Box<dyn FnMut(&[u8]) + Send>>;

pub struct ToolCtx {
    pub cwd: PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub spool_dir: PathBuf,
    pub(crate) freehand: bool,
    pub filter_env: bool,
    pub sandbox: Option<crate::sandbox::Policy>,
    pub credential_vars: Vec<String>,
    /// Variables added to every bash command after the environment filter.
    pub extra_env: Vec<(String, String)>,
    /// Receives the output of a bash command while it runs.
    pub echo: Option<Echo>,
    pub(crate) permission_target: Option<PathBuf>,
    pub(crate) screen_output: bool,
    counter: AtomicU64,
}

impl ToolCtx {
    pub fn new(cwd: PathBuf, cancel: Arc<AtomicBool>) -> Self {
        let session = crate::session::run_id();
        Self {
            cwd,
            cancel,
            spool_dir: config::harn_home()
                .map(|p| p.join("tmp").join(session))
                .unwrap_or_default(),
            freehand: false,
            filter_env: true,
            sandbox: None,
            credential_vars: vec![],
            extra_env: vec![],
            echo: None,
            screen_output: false,
            permission_target: None,
            counter: AtomicU64::new(0),
        }
    }

    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        if path == "~" {
            return config::home_dir().map_err(|e| e.to_string());
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return config::home_dir()
                .map(|home| home.join(rest))
                .map_err(|e| e.to_string());
        }
        Ok(self.cwd.join(Path::new(path)))
    }

    pub fn next_spool(&self) -> PathBuf {
        self.spool_dir.join(format!(
            "{}.txt",
            self.counter.fetch_add(1, Ordering::Relaxed) + 1
        ))
    }
}

pub(crate) fn spec(
    name: &str,
    description: &str,
    properties: Value,
    required: &[&str],
) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters: json!({"type":"object","properties":properties,"required":required}),
    }
}

pub(crate) fn arg<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args[name]
        .as_str()
        .ok_or_else(|| format!("{name} must be a string"))
}

pub(crate) fn number(args: &Value, name: &str, default: u64) -> Result<u64, String> {
    match args.get(name) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| format!("{name} must be a nonnegative integer")),
    }
}

pub(crate) fn output(result: Result<String, String>) -> ToolOutput {
    match result {
        Ok(s) => ToolOutput::ok(s),
        Err(e) => ToolOutput::error(e),
    }
}

pub fn default_tools() -> Vec<Box<dyn Tool>> {
    vec![
        Box::new(read::Read),
        Box::new(write::Write),
        Box::new(edit::Edit),
        Box::new(bash::Bash),
    ]
}

pub fn select(names: &str) -> Result<Vec<Box<dyn Tool>>, String> {
    let mut all = default_tools();
    let mut selected = Vec::new();
    if names.trim().is_empty() {
        return Ok(selected);
    }
    for name in names.split(',').map(str::trim) {
        let index = all
            .iter()
            .position(|t| t.spec().name == name)
            .ok_or_else(|| format!("unknown or duplicate tool: {name}"))?;
        selected.push(all.remove(index));
    }
    Ok(selected)
}
