//! `/undo`: revert the files a turn changed in a git repository.
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Non-ignored files before a turn, held in a private git index.
pub(super) struct Snapshot {
    root: PathBuf,
    index: tempfile::NamedTempFile,
    tree: String,
}

/// What a turn changed: paths to restore from the snapshot and paths it created.
pub(super) struct Undo {
    before: Snapshot,
    restore: Vec<String>,
    created: Vec<String>,
}

fn git(dir: &Path, index: Option<&Path>, args: &[&str], input: &[u8]) -> Option<String> {
    let mut command = Command::new("git");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(input).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Record the work tree without touching refs, the real index or the stash list.
pub(super) fn snapshot(cwd: &Path) -> Option<Snapshot> {
    let root = git(cwd, None, &["rev-parse", "--show-toplevel"], b"")?;
    let root = PathBuf::from(root.trim_end());
    let index = tempfile::NamedTempFile::new().ok()?;
    // Start from the real index so unchanged files keep their cached stat data.
    let real = git(&root, None, &["rev-parse", "--git-path", "index"], b"")?;
    let _ = std::fs::copy(root.join(real.trim_end()), index.path());
    git(&root, Some(index.path()), &["add", "-A"], b"")?;
    let tree = git(&root, Some(index.path()), &["write-tree"], b"")?;
    Some(Snapshot {
        root,
        index,
        tree: tree.trim_end().into(),
    })
}

/// Compare the work tree after a turn with its snapshot.
pub(super) fn finish(before: Snapshot) -> Option<Undo> {
    let after = snapshot(&before.root)?;
    let args = ["diff-tree", "-r", "-z", "--no-renames", "--name-status"];
    let diff = git(
        &before.root,
        None,
        &[&args[..], &[&before.tree, &after.tree]].concat(),
        b"",
    )?;
    let (mut restore, mut created) = (Vec::new(), Vec::new());
    let mut fields = diff.split('\0').filter(|s| !s.is_empty());
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if status == "A" {
            &mut created
        } else {
            &mut restore
        }
        .push(path.to_owned());
    }
    Some(Undo {
        before,
        restore,
        created,
    })
}

impl Undo {
    pub(super) fn is_empty(&self) -> bool {
        self.restore.is_empty() && self.created.is_empty()
    }

    /// Restore changed files and remove created ones. Returns the removed paths.
    pub(super) fn apply(&self) -> Result<Vec<String>, String> {
        let snap = &self.before;
        let paths: Vec<u8> = self
            .restore
            .iter()
            .flat_map(|p| [p.as_bytes(), b"\0"].concat())
            .collect();
        let args = ["checkout-index", "--force", "-z", "--stdin"];
        git(&snap.root, Some(snap.index.path()), &args, &paths)
            .ok_or("git checkout-index failed")?;
        let mut removed = Vec::new();
        for path in &self.created {
            if std::fs::remove_file(snap.root.join(path)).is_ok() {
                removed.push(path.clone());
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverts_only_what_the_turn_changed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| std::fs::write(root.join(path), text).unwrap();
        git(&root, None, &["init", "-q"], b"").unwrap();
        write(".gitignore", "ignored\n");
        write("tracked", "one\n");
        write("conf", "base\n");
        git(&root, None, &["add", "tracked", "conf"], b"").unwrap();
        git(
            &root,
            None,
            &["update-index", "--assume-unchanged", "conf"],
            b"",
        )
        .unwrap();
        write("conf", "local\n");
        write("tracked", "two\n");
        write("notes", "draft\n");
        write("mine", "keep\n");
        std::fs::create_dir(root.join("sub")).unwrap();
        let before = snapshot(&root.join("sub")).unwrap();

        write("tracked", "three\n");
        std::fs::remove_file(root.join("notes")).unwrap();
        write("sub/new", "x");
        write("ignored", "keep");
        git(&root, None, &["add", "sub/new"], b"").unwrap();
        let undo = finish(before).unwrap();
        assert!(!undo.is_empty());

        // Changes after the turn belong to the user.
        write("mine", "edited\n");
        write("export.md", "kept");
        assert_eq!(undo.apply().unwrap(), vec!["sub/new".to_string()]);
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        assert_eq!(read("tracked"), "two\n");
        assert_eq!(read("notes"), "draft\n");
        assert_eq!(read("mine"), "edited\n");
        assert_eq!(read("conf"), "local\n");
        assert_eq!(read("export.md"), "kept");
        assert!(root.join("ignored").exists() && !root.join("sub/new").exists());
    }
}
