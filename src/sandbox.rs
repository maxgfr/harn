//! Native tool policy. Only children enter the OS sandbox.
use crate::tools::{Tool, ToolCtx, ToolOutput, edit::Edit, write::Write};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[cfg(target_os = "linux")]
mod linux;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Root {
    path: PathBuf,
    identity: (u64, u64),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    roots: Vec<Root>,
    pub network: bool,
    helper: PathBuf,
    spool_identity: Option<(u64, u64)>,
}

fn directory_identity(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

impl Policy {
    /// A policy for tests of what the model is told, not of what is enforced.
    #[cfg(test)]
    pub(crate) fn fixture(network: bool) -> Self {
        Self {
            roots: vec![],
            network,
            helper: PathBuf::new(),
            spool_identity: None,
        }
    }

    pub(crate) fn spool_handle(&self, path: &Path) -> io::Result<fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_DIRECTORY | nix::libc::O_NOFOLLOW)
            .open(path)?;
        if Some(directory_identity(&dir.metadata()?)) != self.spool_identity {
            return Err(io::Error::other(
                "sandbox spool directory changed since startup",
            ));
        }
        Ok(dir)
    }

    /// Probe the sandbox for these roots. Embedders should pass the absolute
    /// path to the harn CLI as the helper executable.
    pub fn workspace(cwd: &Path, spool: &Path, network: bool, helper: PathBuf) -> io::Result<Self> {
        crate::config::private_dir(spool)?;
        let mut policy = Self {
            roots: vec![],
            network,
            helper,
            spool_identity: None,
        };
        // The model may rewrite its project notes, kept under harn's home.
        let notes = crate::config::harn_home()
            .map(|home| home.join("notes"))
            .ok()
            .filter(|dir| crate::config::private_dir(dir).is_ok());
        let fixed = [cwd, &std::env::temp_dir(), Path::new("/tmp"), spool];
        for path in fixed.into_iter().chain(notes.as_deref()) {
            let path = path.canonicalize()?;
            if !policy.roots.iter().any(|r| r.path == path) {
                let identity = directory_identity(&path.metadata()?);
                policy.roots.push(Root { path, identity });
            }
        }
        policy.spool_identity = Some(directory_identity(&spool.metadata()?));
        policy.probe()?;
        Ok(policy)
    }

    fn probe(&self) -> io::Result<()> {
        let out = self.command("/usr/bin/true")?.output().map_err(|e| {
            #[cfg(target_os = "linux")]
            let executable = "/usr/bin/bwrap (Bubblewrap)";
            #[cfg(not(target_os = "linux"))]
            let executable = "/usr/bin/sandbox-exec";
            io::Error::other(format!("could not launch {executable}: {e}"))
        })?;
        if out.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "sandbox unavailable: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }

    pub fn available(network: bool, helper: PathBuf) -> io::Result<()> {
        Self {
            roots: vec![],
            network,
            helper,
            spool_identity: None,
        }
        .probe()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> io::Result<Command> {
        use std::{ffi::OsString, fmt::Write};
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        let mut profile = include_str!("sandbox/workspace.sbpl").to_owned();
        for (index, root) in self.roots.iter().enumerate() {
            let mut parameter = OsString::from(format!("-DROOT{index}="));
            parameter.push(&root.path);
            cmd.arg(parameter);
            writeln!(
                profile,
                "(allow file-write* (subpath (param \"ROOT{index}\")))"
            )
            .unwrap();
        }
        if self.network {
            profile.push_str(include_str!("sandbox/network.sbpl"));
        }
        cmd.arg("-p").arg(profile).arg(program);
        Ok(cmd)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> io::Result<Command> {
        // Landlock does not mediate chmod, utimensat or extended attributes.
        // Mount the rest of the filesystem read-only before starting the helper.
        let mut cmd = Command::new("/usr/bin/bwrap");
        cmd.args([
            "--die-with-parent",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--remount-ro",
            "/proc",
            "--cap-drop",
            "ALL",
        ]);
        if !self.network {
            cmd.arg("--unshare-net");
        }
        for dev in ["/dev/null", "/dev/tty"] {
            cmd.args(["--dev-bind", dev, dev]);
        }
        for root in &self.roots {
            if !self
                .roots
                .iter()
                .any(|other| other.path != root.path && root.path.starts_with(&other.path))
            {
                cmd.arg("--bind").arg(&root.path).arg(&root.path);
            }
        }
        cmd.arg("--").arg(&self.helper);
        cmd.args(["__sandbox-exec", "--policy"])
            .arg(serde_json::to_string(self)?)
            .arg("--")
            .arg(program);
        Ok(cmd)
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub(crate) fn command(&self, _: impl AsRef<OsStr>) -> io::Result<Command> {
        Err(io::Error::other("sandbox unavailable on this OS"))
    }

    fn checked_target(&self, path: &Path) -> Result<PathBuf, String> {
        // Find an existing ancestor before creating anything. Follow dangling
        // links too, so diagnostics identify the eventual write destination.
        let mut ancestor = path.to_owned();
        let mut missing = Vec::new();
        let mut links = 0;
        let mut target = loop {
            match ancestor.canonicalize() {
                Ok(target) => break target,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("sandbox: {}: {e}", ancestor.display())),
            }
            if let Ok(link) = fs::read_link(&ancestor) {
                links += 1;
                if links > 40 {
                    return Err("sandbox: too many symbolic links".into());
                }
                ancestor.pop();
                ancestor.push(link);
            } else {
                let name = ancestor
                    .file_name()
                    .ok_or_else(|| format!("sandbox: cannot resolve {}", path.display()))?;
                missing.push(name.to_owned());
                ancestor.pop();
            }
        };
        target.extend(missing.into_iter().rev());
        if self.roots.iter().any(|root| target.starts_with(&root.path)) {
            Ok(target)
        } else {
            Err(format!(
                "sandbox: {} is outside the workspace and allowed temp directories",
                target.display()
            ))
        }
    }

    pub(crate) fn file_tool(&self, name: &str, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        let run = || -> Result<ToolOutput, String> {
            let path = ctx.resolve(crate::tools::arg(args, "path")?)?;
            let path = if let Some(bound) = &ctx.permission_target {
                if self.checked_target(bound)? != *bound {
                    return Err("permission target changed".into());
                }
                bound.clone()
            } else {
                self.checked_target(&path)?
            };
            let mut args = args.clone();
            args["path"] = serde_json::to_value(path).map_err(|e| e.to_string())?;
            // The OS checks every actual write even if a directory is renamed
            // between the friendly path check and the tool's atomic replacement.
            let mut child = self
                .command(&self.helper)
                .map_err(|e| e.to_string())?
                .args(["__sandbox-file", name])
                .args(ctx.permission_target.as_ref().map(|_| "--bound"))
                .current_dir(&ctx.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let sent = serde_json::to_writer(child.stdin.take().unwrap(), &args);
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!(
                    "sandbox file tool failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            sent.map_err(|e| e.to_string())?;
            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
        };
        run().unwrap_or_else(ToolOutput::error)
    }
}

/// Internal executable entry points, dispatched before loading user configuration.
#[doc(hidden)]
pub fn helper() -> io::Result<bool> {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(OsStr::to_str) {
        #[cfg(target_os = "linux")]
        Some("__sandbox-exec") => {
            use std::os::unix::process::CommandExt;
            if args.next().as_deref() != Some(OsStr::new("--policy")) {
                return Err(io::Error::other("missing sandbox policy"));
            }
            let policy: Policy = serde_json::from_str(
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .as_deref()
                    .unwrap_or(""),
            )?;
            if args.next().as_deref() != Some(OsStr::new("--")) {
                return Err(io::Error::other("missing sandbox command separator"));
            }
            let program = args
                .next()
                .ok_or_else(|| io::Error::other("missing sandbox command"))?;
            linux::apply(&policy)
                .map_err(|e| io::Error::other(format!("Landlock sandbox: {e}")))?;
            Err(Command::new(program).args(args).exec())
        }
        Some("__sandbox-file") => {
            let tool: &dyn Tool = match args.next().as_deref().and_then(OsStr::to_str) {
                Some("write") => &Write,
                Some("edit") => &Edit,
                _ => return Err(io::Error::other("invalid sandbox file tool")),
            };
            let bound = args.next().as_deref() == Some(OsStr::new("--bound"));
            let args: Value = serde_json::from_reader(io::stdin().lock())?;
            let mut ctx = ToolCtx::new(std::env::current_dir()?, Default::default());
            if bound {
                ctx.permission_target = Some(
                    args["path"]
                        .as_str()
                        .ok_or_else(|| io::Error::other("missing bound path"))?
                        .into(),
                );
            }
            serde_json::to_writer(io::stdout().lock(), &tool.run(&args, &ctx))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}
