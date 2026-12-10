//! `/undo`: restore the files a turn changed in a git repository.
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// A private git index holding every non-ignored file as it was before a turn.
pub(super) struct Snapshot {
    root: PathBuf,
    index: tempfile::NamedTempFile,
}

fn git(dir: &Path, index: Option<&Path>, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let out = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Record the work tree without touching refs, the real index or the stash list.
pub(super) fn snapshot(cwd: &Path) -> Option<Snapshot> {
    let root = PathBuf::from(git(cwd, None, &["rev-parse", "--show-toplevel"])?.trim_end());
    let index = tempfile::NamedTempFile::new().ok()?;
    // Start from the real index so unchanged files keep their cached stat data.
    let real = git(&root, None, &["rev-parse", "--git-path", "index"])?;
    let _ = std::fs::copy(root.join(real.trim_end()), index.path());
    git(&root, Some(index.path()), &["add", "-A"])?;
    Some(Snapshot { root, index })
}

/// Restore the recorded files and remove files created since. Returns the removed paths.
pub(super) fn restore(snap: &Snapshot) -> Result<Vec<String>, String> {
    let (root, index) = (&snap.root, Some(snap.index.path()));
    git(root, index, &["checkout-index", "--all", "--force"])
        .ok_or("git checkout-index failed; files are unchanged")?;
    let created = git(
        root,
        index,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .ok_or("could not list new files")?;
    let mut removed = Vec::new();
    for path in created.split('\0').filter(|p| !p.is_empty()) {
        if std::fs::remove_file(root.join(path)).is_ok() {
            removed.push(path.to_owned());
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_edits_deletions_and_removes_new_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git(&root, None, &["init", "-q"]).unwrap();
        std::fs::write(root.join(".gitignore"), "ignored\n").unwrap();
        std::fs::write(root.join("tracked"), "one\n").unwrap();
        git(&root, None, &["add", "tracked"]).unwrap();
        std::fs::write(root.join("tracked"), "two\n").unwrap();
        std::fs::write(root.join("notes"), "draft\n").unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        let snap = snapshot(&root.join("sub")).unwrap();

        std::fs::write(root.join("tracked"), "three\n").unwrap();
        std::fs::remove_file(root.join("notes")).unwrap();
        std::fs::write(root.join("sub/new"), "x").unwrap();
        std::fs::write(root.join("ignored"), "keep").unwrap();
        git(&root, None, &["add", "sub/new"]).unwrap();

        assert_eq!(restore(&snap).unwrap(), vec!["sub/new".to_string()]);
        assert_eq!(
            std::fs::read_to_string(root.join("tracked")).unwrap(),
            "two\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("notes")).unwrap(),
            "draft\n"
        );
        assert!(root.join("ignored").exists());
        std::fs::write(root.join("fresh"), "x").unwrap();
        assert_eq!(restore(&snap).unwrap(), vec!["fresh".to_string()]);
        assert!(!root.join("fresh").exists());
    }
}
