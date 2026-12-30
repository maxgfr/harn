use super::{args::Result, output};
use harn::{
    config::Config,
    hooks::{Hooks, trust},
    terminal::Filter,
};
use std::{
    fs::OpenOptions,
    io::{IsTerminal, Write},
    path::Path,
};

fn line(s: &str) {
    println!("{}", Filter::default().push(s));
}
fn describe(set: &Hooks, emit: &mut dyn FnMut(&str)) {
    emit(&format!(
        "Project {} ({})",
        set.root.display(),
        set.trust_state
    ));
    for r in set.handlers() {
        emit(&format!(
            "{} {:?} {:?}[{}].hooks[{}] matcher={:?} command={:?}",
            r.file.display(),
            r.dialect,
            r.event,
            r.group,
            r.index,
            r.matcher,
            r.command
        ));
    }
    for msg in set.diagnostics.iter().chain(&set.errors) {
        emit(msg);
    }
}

fn controlling_terminal() -> Result<std::fs::File> {
    let tty = open_tty().map_err(|_| "trust requires a controlling terminal or --yes")?;
    if !tty.is_terminal() {
        return Err("trust requires a controlling terminal or --yes".into());
    }
    Ok(tty)
}

fn open_tty() -> std::io::Result<std::fs::File> {
    OpenOptions::new().read(true).write(true).open("/dev/tty")
}

/// Whether the user answers yes, or None when `cancelled` first. The reads do not block:
/// macOS cannot poll this device.
fn answer(tty: &mut std::fs::File, cancelled: impl Fn() -> bool) -> Option<bool> {
    use nix::fcntl::{FcntlArg::F_SETFL, OFlag, fcntl};
    use std::{io::Read, time::Duration};
    if fcntl(&*tty, F_SETFL(OFlag::O_NONBLOCK)).is_err() {
        return Some(false);
    }
    let mut answer = Vec::new();
    let mut bytes = [0; 128];
    while !cancelled() {
        match tty.read(&mut bytes) {
            Ok(0) => return Some(false),
            Ok(n) => {
                answer.extend_from_slice(&bytes[..n]);
                if answer.ends_with(b"\n") {
                    let answer = String::from_utf8_lossy(&answer).to_ascii_lowercase();
                    return Some(matches!(answer.trim(), "y" | "yes"));
                }
                if answer.len() >= 4096 {
                    return Some(false);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(30))
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Some(false),
        }
    }
    // Leave the question's line.
    let _ = tty.write_all(b"\n");
    None
}

fn confirm(mut tty: std::fs::File, question: &str) -> Result<bool> {
    // A trust review can start inside a turn, while Esc is being watched.
    let ask = || {
        write!(tty, "{question} [y/N] ")?;
        tty.flush()?;
        answer(&mut tty, super::signals::stopping).ok_or_else(|| "cancelled".into())
    };
    super::ui::hidden(|| super::editor::line_mode(ask))
}

fn review(config: &Config, root: &Path, yes: bool) -> Result<bool> {
    let snap = trust::Snapshot::read(root)?;
    let set = Hooks::load(root, config, Some(&snap))?;
    let mut review = String::new();
    let mut emit = |s: &str| {
        review.push_str(&Filter::default().push(s));
        review.push('\n');
    };
    emit(&format!(
        "Review project {}\nHook commands run as you, outside the tool sandbox.",
        root.display()
    ));
    for p in &snap.files {
        emit(&format!("  {p:?}"));
    }
    emit(&format!("Manifest {}", snap.fingerprint.manifest));
    describe(&set, &mut emit);
    for r in set.handlers() {
        for word in r.command.split_whitespace() {
            let word = word.trim_matches(['\'', '"', ';']);
            let path = Path::new(word);
            if path.is_relative()
                && root.join(path).is_file()
                && !snap.files.iter().any(|p| root.join(p) == root.join(path))
            {
                emit(&format!(
                    "  Project dependency outside the manifest: {path:?}"
                ));
            }
        }
    }
    let tty = if yes {
        eprint!("{review}");
        None
    } else {
        let mut tty = controlling_terminal()?;
        tty.write_all(review.as_bytes())?;
        Some(tty)
    };
    set.validate()?;
    if match tty {
        Some(tty) => confirm(tty, "Trust these project files?")?,
        None => true,
    } {
        trust::update(root, Some(&snap.fingerprint))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub(super) fn command(config: &Config, cwd: &Path, args: &[String]) -> Result<()> {
    if args[0] == "hooks" {
        if args.len() != 1 {
            return Err("usage: harn hooks".into());
        }
        let root = trust::project_root(cwd)?;
        let set = match Hooks::discover(&root, config) {
            Err(e) if e.to_string().starts_with("project_trust_changed") => {
                let mut set = Hooks::load(&root, config, None)?;
                set.trust_state = "stale";
                set.errors.push("project_trust_changed".into());
                set
            }
            result => result?,
        };
        describe(&set, &mut line);
        return Ok(set.validate()?);
    }
    if args[1..] == ["--list"] {
        for (root, grant) in trust::grants()? {
            let state = if trust::Snapshot::read(&root).is_ok_and(|s| s.fingerprint == grant) {
                "current"
            } else {
                "stale"
            };
            line(&format!(
                "{state}  {}  config={}  manifest={}",
                root.display(),
                grant.config.as_deref().unwrap_or("missing"),
                grant.manifest
            ));
        }
        return Ok(());
    }
    let mut yes = false;
    let mut revoke = false;
    let mut path = None;
    for arg in &args[1..] {
        match arg.as_str() {
            "--yes" if !yes => yes = true,
            "--revoke" if !revoke => revoke = true,
            s if !s.starts_with('-') && path.is_none() => path = Some(cwd.join(s)),
            _ => return Err("usage: harn trust [--yes | --revoke] [PATH] | --list".into()),
        }
    }
    let root = trust::project_root(path.as_deref().unwrap_or(cwd))?;
    if revoke {
        if yes {
            return Err("--yes is for accepting trust".into());
        }
        trust::update(&root, None)?;
        line(&format!("Revoked {}", root.display()));
    } else if review(config, &root, yes)? {
        line(&format!("Trusted {}", root.display()));
    } else {
        return Err("project trust declined".into());
    }
    Ok(())
}

pub(super) fn activate(
    config: &Config,
    root: &Path,
    interactive: bool,
    user_only: &mut bool,
) -> Result<Hooks> {
    let set = match Hooks::at_root(root, config) {
        Err(e) if e.to_string().starts_with("project_trust_changed") && interactive => {
            if !*user_only {
                output::status("[harn] project_trust_changed")?;
                let accepted = match review(config, root, false) {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        output::status(&format!("Project review failed: {error}"))?;
                        false
                    }
                };
                if !accepted {
                    if !confirm(controlling_terminal()?, "Continue with user hooks only?")? {
                        return Err(e.into());
                    }
                    *user_only = true;
                }
            }
            if *user_only {
                Hooks::load(root, config, None)?
            } else {
                Hooks::at_root(root, config)?
            }
        }
        result => result?,
    };
    set.validate()?;
    Ok(set)
}

pub(super) fn doctor(config: &Config, cwd: &Path) -> bool {
    let result = trust::project_root(cwd)
        .and_then(|root| Hooks::discover(&root, config))
        .and_then(|s| {
            s.validate()?;
            Ok(format!(
                "{} active, project {}",
                s.handlers().len(),
                s.trust_state
            ))
        });
    let ok = result.is_ok();
    line(&format!(
        "hooks: {}",
        result.unwrap_or_else(|e| e.to_string())
    ));
    ok
}

pub(super) fn approval(
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Option<harn::agent::ApprovalCallback> {
    let mut tty = open_tty().ok()?;
    Some(Box::new(move |req| {
        let ask = || {
            if write!(
                tty,
                "[harn] allow {}: {}? ({}) [y/N] ",
                req.name, req.summary, req.reason
            )
            .and_then(|_| tty.flush())
            .is_err()
            {
                return false;
            }
            answer(&mut tty, || {
                cancel.load(std::sync::atomic::Ordering::Acquire)
            }) == Some(true)
        };
        super::ui::hidden(|| super::editor::line_mode(ask))
    }))
}
