//! `/undo` and `/diff`: revert or show the files a turn changed in a git repository.
use nix::{
    fcntl::{AtFlags, OFlag, openat},
    sys::stat::{Mode, fstatat},
    unistd::{UnlinkatFlags, unlinkat},
};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

/// Non-ignored files before a turn, held in a private git index.
pub(super) struct Snapshot {
    root: PathBuf,
    /// The repository folder itself, whatever its path leads to later.
    dir: File,
    index: tempfile::NamedTempFile,
    tree: String,
    /// Ignored files, and folders whose whole content is ignored.
    ignored: HashSet<PathBuf>,
}

/// What a turn changed: paths to restore from the snapshot and paths it created.
pub(super) struct Undo {
    before: Snapshot,
    /// The folders that led to those paths when the turn ended.
    folders: HashMap<PathBuf, FolderId>,
    restore: Vec<PathBuf>,
    created: Vec<PathBuf>,
    /// The work tree when the turn ended.
    after: String,
    lines: (u64, u64),
}

/// Most changed files `/diff` shows, and most bytes it reads.
const DIFF_FILES: usize = 200;
const DIFF_BYTES: u64 = 1024 * 1024;

/// What one `/undo` did. Paths in `left` stay in the undo for another try.
#[derive(Default)]
pub(super) struct Report {
    pub restored: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    pub left: Vec<(PathBuf, String)>,
}

/// A folder stays the same when it is neither moved away nor replaced. The birth
/// time tells apart a new folder that reuses the inode of a deleted one.
type FolderId = (u64, u64, Option<SystemTime>);

fn folder_id(meta: &Metadata) -> FolderId {
    (meta.dev(), meta.ino(), meta.created().ok())
}

/// Open the parent folder of a repository path without following any link, checking
/// each folder on the way.
fn parent(
    root: &File,
    path: &Path,
    check: &mut dyn FnMut(&Path, FolderId) -> bool,
) -> io::Result<File> {
    let replaced = || io::Error::other("its folder was moved or replaced");
    let mut dir = root.try_clone()?;
    let mut walked = PathBuf::new();
    for part in path.parent().into_iter().flat_map(Path::components) {
        let Component::Normal(part) = part else {
            return Err(io::Error::other("invalid path"));
        };
        let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        dir = match openat(&dir, part, flags, Mode::empty()) {
            Ok(fd) => fd.into(),
            Err(nix::errno::Errno::ELOOP | nix::errno::Errno::ENOTDIR) => return Err(replaced()),
            Err(e) => return Err(e.into()),
        };
        walked.push(part);
        if !check(&walked, folder_id(&dir.metadata()?)) {
            return Err(replaced());
        }
    }
    Ok(dir)
}

fn git(dir: &Path, index: Option<&Path>, args: &[&str], input: &[u8]) -> Option<Vec<u8>> {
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
    out.status.success().then_some(out.stdout)
}

/// The path git printed on one line.
fn printed(out: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(out.strip_suffix(b"\n").unwrap_or(out)))
}

fn fields(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|b| *b == 0).filter(|s| !s.is_empty())
}

/// Record the work tree without touching refs, the real index or the stash list.
pub(super) fn snapshot(cwd: &Path) -> Option<Snapshot> {
    let root = git(cwd, None, &["rev-parse", "--show-toplevel"], b"")?;
    let root = printed(&root).to_owned();
    let index = tempfile::NamedTempFile::new().ok()?;
    // Start from the real index so unchanged files keep their cached stat data.
    let real = git(&root, None, &["rev-parse", "--git-path", "index"], b"")?;
    if std::fs::copy(root.join(printed(&real)), index.path()).is_err() {
        // Nothing was ever added: git refuses an empty file but creates a missing one.
        let _ = std::fs::remove_file(index.path());
    }
    git(&root, Some(index.path()), &["add", "-A"], b"")?;
    let tree = git(&root, Some(index.path()), &["write-tree"], b"")?;
    // The turn may change the ignore rules: these files would then look created by it.
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--ignore-submodules",
        "--untracked-files=normal",
        "--ignored=matching",
    ];
    let status = git(&root, Some(index.path()), &args, b"")?;
    let ignored = fields(&status)
        .filter_map(|line| line.strip_prefix(b"!! "))
        .map(|path| PathBuf::from(OsStr::from_bytes(path)))
        .collect();
    Some(Snapshot {
        dir: File::open(&root).ok()?,
        root,
        index,
        tree: String::from_utf8(tree).ok()?.trim_end().into(),
        ignored,
    })
}

/// Compare the work tree after a turn with its snapshot. harn's own folder `home` is left
/// out: it holds the running conversation and may be inside the repository.
pub(super) fn finish(before: Snapshot, home: Option<&Path>) -> Option<Undo> {
    let after = snapshot(&before.root)?;
    let home = home.and_then(|home| home.canonicalize().ok());
    let home = home
        .as_deref()
        .and_then(|home| home.strip_prefix(&before.root).ok())
        .filter(|home| *home != Path::new(""));
    let args = ["diff-tree", "-r", "-z", "--no-renames", "--name-status"];
    let diff = git(
        &before.root,
        None,
        &[&args[..], &[&before.tree, &after.tree]].concat(),
        b"",
    )?;
    let (mut restore, mut created) = (Vec::new(), Vec::new());
    let mut folders = HashMap::new();
    let mut fields = fields(&diff);
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        let path = Path::new(OsStr::from_bytes(path));
        if status == b"A" && path.ancestors().any(|p| before.ignored.contains(p)) {
            continue;
        }
        if home.is_some_and(|home| path.starts_with(home)) {
            continue;
        }
        // A folder that is missing or unreadable now is simply not recorded.
        let _ = parent(&before.dir, path, &mut |folder, id| {
            folders.insert(folder.to_owned(), id);
            true
        });
        if status == b"A" {
            &mut created
        } else {
            &mut restore
        }
        .push(path.to_owned());
    }
    let mut undo = Undo {
        before,
        folders,
        restore,
        created,
        after: after.tree,
        lines: (0, 0),
    };
    if !undo.is_empty() {
        undo.lines = undo.count_lines().unwrap_or_default();
    }
    Some(undo)
}

impl Undo {
    pub(super) fn is_empty(&self) -> bool {
        self.restore.is_empty() && self.created.is_empty()
    }

    /// Lines added and removed in the changed files; binary files count none.
    fn count_lines(&self) -> Option<(u64, u64)> {
        let args = ["diff-tree", "-r", "-z", "--no-renames", "--numstat"];
        let trees = [self.before.tree.as_str(), &self.after];
        let out = git(&self.before.root, None, &[&args[..], &trees].concat(), b"")?;
        let changed: HashSet<&Path> = self.paths().collect();
        let mut total = (0, 0);
        for line in fields(&out) {
            let mut parts = line.splitn(3, |b| *b == b'\t');
            let mut count = || {
                let text = std::str::from_utf8(parts.next()?).ok()?;
                Some(text.parse::<u64>().unwrap_or(0))
            };
            let (added, removed) = (count()?, count()?);
            if changed.contains(Path::new(OsStr::from_bytes(parts.next()?))) {
                total = (total.0 + added, total.1 + removed);
            }
        }
        Some(total)
    }

    fn paths(&self) -> impl Iterator<Item = &Path> {
        self.restore
            .iter()
            .chain(&self.created)
            .map(PathBuf::as_path)
    }

    /// Such as `2 files +14 −3`, or `None` without changes.
    pub(super) fn summary(&self) -> Option<String> {
        let files = self.restore.len() + self.created.len();
        let (added, removed) = self.lines;
        let word = if files == 1 { "file" } else { "files" };
        (files > 0).then(|| format!("{files} {word} +{added} −{removed}"))
    }

    /// The start of the turn's diff, and whether there is more.
    pub(super) fn diff(&self) -> io::Result<(String, bool)> {
        let mut paths: Vec<&Path> = self.paths().collect();
        paths.sort();
        let mut child = Command::new("git")
            .args(["--literal-pathspecs", "-c", "core.quotePath=false"])
            .args(["diff-tree", "-r", "-p", "--no-renames"])
            .args(["--no-ext-diff", "--no-textconv", "--no-color"])
            .args([&self.before.tree, &self.after])
            .arg("--")
            .args(paths.iter().take(DIFF_FILES))
            .current_dir(&self.before.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut bytes = Vec::new();
        let mut out = child.stdout.take().unwrap().take(DIFF_BYTES + 1);
        let read = out.read_to_end(&mut bytes);
        let more = bytes.len() as u64 > DIFF_BYTES;
        if more {
            let _ = child.kill();
        }
        let status = child.wait()?;
        read?;
        if !more && !status.success() {
            return Err(io::Error::other("git diff-tree failed"));
        }
        Ok((
            String::from_utf8_lossy(&bytes).into_owned(),
            more || paths.len() > DIFF_FILES,
        ))
    }

    fn parent(&self, path: &Path) -> io::Result<File> {
        parent(&self.before.dir, path, &mut |folder, id| {
            self.folders.get(folder).is_none_or(|known| *known == id)
        })
    }

    /// Remove a created path. False when it is already gone.
    fn remove(&self, path: &Path) -> io::Result<bool> {
        let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
        let name = path.file_name().unwrap_or_default();
        let removed = self
            .parent(path)
            .and_then(|dir| Ok(unlinkat(&dir, name, UnlinkatFlags::NoRemoveDir)?));
        match removed {
            Ok(()) => Ok(true),
            Err(e) if gone(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Check that writing a path back touches nothing else: git would empty a folder
    /// found in its place and replace a link found on the way.
    fn writable(&self, path: &Path) -> io::Result<()> {
        let name = path.file_name().unwrap_or_default();
        let found = self
            .parent(path)
            .and_then(|dir| Ok(fstatat(&dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)?));
        match found {
            Ok(stat) if stat.st_mode & nix::libc::S_IFMT == nix::libc::S_IFDIR => {
                Err(io::Error::other("a folder is in its place"))
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Tracked paths whose work tree content is not the one from before the turn.
    fn differing(&self) -> Result<HashSet<PathBuf>, String> {
        let snap = &self.before;
        let index = Some(snap.index.path());
        // Exits nonzero when a file differs; diff-files then names it.
        let _ = git(&snap.root, index, &["update-index", "-q", "--refresh"], b"");
        let args = ["diff-files", "--name-only", "-z"];
        let out = git(&snap.root, index, &args, b"").ok_or("git diff-files failed")?;
        Ok(fields(&out)
            .map(|p| PathBuf::from(OsStr::from_bytes(p)))
            .collect())
    }

    /// Restore changed files and remove created ones. What fails stays for another try.
    pub(super) fn apply(&mut self) -> Result<Report, String> {
        let known = self.before.dir.metadata().map_err(|e| e.to_string())?;
        if !std::fs::metadata(&self.before.root)
            .is_ok_and(|now| folder_id(&now) == folder_id(&known))
        {
            return Err("the repository folder was moved or replaced".into());
        }
        let mut report = Report::default();
        // Created paths go first: one may stand where a changed file has to return.
        let returning: HashSet<&Path> = self.restore.iter().map(PathBuf::as_path).collect();
        for path in &self.created {
            match self.remove(path) {
                Ok(true) => {
                    report.removed.push(path.clone());
                    for folder in path.ancestors().skip(1) {
                        if !folder.ancestors().any(|file| returning.contains(file)) {
                            break;
                        }
                        let _ = std::fs::remove_dir(self.before.root.join(folder));
                    }
                }
                Ok(false) => {}
                Err(e) => report.left.push((path.clone(), e.to_string())),
            }
        }
        self.created = report.left.iter().map(|(path, _)| path.clone()).collect();

        let changed = match self.differing() {
            Ok(changed) => changed,
            Err(e) => {
                let kept = self.restore.iter().map(|path| (path.clone(), e.clone()));
                report.left.extend(kept);
                return Ok(report);
            }
        };
        self.restore.retain(|path| changed.contains(path));
        let mut input = Vec::new();
        let mut asked = Vec::new();
        for path in &self.restore {
            match self.writable(path) {
                Ok(()) => {
                    input.extend_from_slice(path.as_os_str().as_bytes());
                    input.push(0);
                    asked.push(path.clone());
                }
                Err(e) => report.left.push((path.clone(), e.to_string())),
            }
        }
        if !asked.is_empty() {
            let args = ["checkout-index", "--force", "-z", "--stdin"];
            let index = Some(self.before.index.path());
            // One failure does not stop the others: look at the files, not at the exit code.
            let _ = git(&self.before.root, index, &args, &input);
            let changed = self.differing();
            for path in asked {
                if changed.as_ref().map_or(true, |c| c.contains(&path)) {
                    report.left.push((path, "git could not restore it".into()));
                } else {
                    report.restored.push(path);
                }
            }
        }
        let done: HashSet<&PathBuf> = report.restored.iter().collect();
        self.restore.retain(|path| !done.contains(path));
        Ok(report)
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
        let mut undo = finish(before, None).unwrap();
        assert!(!undo.is_empty());

        // Changes after the turn belong to the user.
        write("mine", "edited\n");
        write("export.md", "kept");
        let report = undo.apply().unwrap();
        assert_eq!(report.removed, [Path::new("sub/new")]);
        assert_eq!(report.restored, [Path::new("notes"), Path::new("tracked")]);
        assert!(report.left.is_empty() && undo.is_empty());
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        assert_eq!(read("tracked"), "two\n");
        assert_eq!(read("notes"), "draft\n");
        assert_eq!(read("mine"), "edited\n");
        assert_eq!(read("conf"), "local\n");
        assert_eq!(read("export.md"), "kept");
        assert!(root.join("ignored").exists() && !root.join("sub/new").exists());
    }

    /// A repository with one commit-free turn: `build/old` changes, `build/out` is new.
    fn turn() -> (tempfile::TempDir, PathBuf, Undo) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("build")).unwrap();
        let root = root.canonicalize().unwrap();
        git(&root, None, &["init", "-q"], b"").unwrap();
        std::fs::write(root.join("build/old"), "before\n").unwrap();
        let before = snapshot(&root).unwrap();
        std::fs::write(root.join("build/old"), "after the turn\n").unwrap();
        std::fs::write(root.join("build/out"), "generated\n").unwrap();
        let undo = finish(before, None).unwrap();
        (dir, root, undo)
    }

    #[test]
    fn counts_and_shows_what_the_turn_changed() {
        let (_dir, root, undo) = turn();
        assert_eq!(undo.summary().unwrap(), "2 files +2 −1");
        // The diff is about the turn, not about what came later.
        std::fs::write(root.join("build/old"), "later\n").unwrap();
        let (text, more) = undo.diff().unwrap();
        assert!(!more);
        assert!(text.contains("-before\n+after the turn\n"), "{text}");
        assert!(text.contains("+++ b/build/out\n@@ -0,0 +1 @@\n+generated\n"));

        // Names are taken literally; binary files count no lines; a large diff stops.
        let before = snapshot(&root).unwrap();
        std::fs::write(root.join("*"), "star\n").unwrap();
        std::fs::write(root.join("blob"), [0, 1, 2, 10, 0]).unwrap();
        let undo = finish(before, None).unwrap();
        assert_eq!(undo.summary().unwrap(), "2 files +1 −0");
        assert_eq!(undo.diff().unwrap().0.matches("diff --git").count(), 2);
        let before = snapshot(&root).unwrap();
        std::fs::write(root.join("large"), "line\n".repeat(400_000)).unwrap();
        let undo = finish(before, None).unwrap();
        let (text, more) = undo.diff().unwrap();
        assert!(more && text.len() as u64 <= DIFF_BYTES + 3);
        assert_eq!(undo.summary().unwrap(), "1 file +400000 −0");
        let before = snapshot(&root).unwrap();
        assert_eq!(finish(before, None).unwrap().summary(), None);
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    fn left(report: &Report) -> Vec<&str> {
        let mut paths: Vec<_> = report.left.iter().map(|l| l.0.to_str().unwrap()).collect();
        paths.sort();
        paths
    }

    #[test]
    fn never_reaches_files_through_a_replaced_folder() {
        for link in [true, false] {
            let (dir, root, mut undo) = turn();
            // The user moves the folder and puts another one, or a link, in its place.
            std::fs::rename(root.join("build"), root.join("moved")).unwrap();
            let other = if link {
                let other = dir.path().join("other");
                std::os::unix::fs::symlink(&other, root.join("build")).unwrap();
                other
            } else {
                root.join("build")
            };
            std::fs::create_dir(&other).unwrap();
            for name in ["old", "out"] {
                std::fs::write(other.join(name), "mine\n").unwrap();
            }
            let report = undo.apply().unwrap();
            assert_eq!(left(&report), ["build/old", "build/out"]);
            assert!(report.restored.is_empty() && report.removed.is_empty());
            assert_eq!(read(other.join("old")), "mine\n");
            assert_eq!(read(other.join("out")), "mine\n");
            assert_eq!(root.join("build").is_symlink(), link);

            // Once the folder is back, the same undo works.
            if link {
                std::fs::remove_file(root.join("build")).unwrap();
            } else {
                std::fs::remove_dir_all(root.join("build")).unwrap();
            }
            std::fs::rename(root.join("moved"), root.join("build")).unwrap();
            let report = undo.apply().unwrap();
            assert!(report.left.is_empty() && undo.is_empty());
            assert_eq!(read(root.join("build/old")), "before\n");
            assert!(!root.join("build/out").exists());
        }
    }

    #[test]
    fn failures_are_reported_and_can_be_retried() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root, mut undo) = turn();
        std::fs::write(root.join("build/old"), "read-only folder\n").unwrap();
        let mode = |m| {
            let permissions = std::fs::Permissions::from_mode(m);
            std::fs::set_permissions(root.join("build"), permissions).unwrap();
        };
        mode(0o555);
        // Root ignores permissions.
        if std::fs::write(root.join("build/probe"), "").is_ok() {
            return;
        }
        let report = undo.apply().unwrap();
        assert_eq!(left(&report), ["build/old", "build/out"]);
        assert!(report.restored.is_empty() && report.removed.is_empty());
        assert!(root.join("build/out").exists() && !undo.is_empty());
        mode(0o755);
        let report = undo.apply().unwrap();
        assert_eq!(report.restored, [Path::new("build/old")]);
        assert_eq!(report.removed, [Path::new("build/out")]);
        assert!(undo.is_empty());
        assert_eq!(read(root.join("build/old")), "before\n");
    }

    #[test]
    fn a_file_replaced_by_a_folder_returns_without_erasing_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git(&root, None, &["init", "-q"], b"").unwrap();
        std::fs::write(root.join("a"), "file\n").unwrap();
        let before = snapshot(&root).unwrap();
        std::fs::remove_file(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/new"), "x").unwrap();
        let mut undo = finish(before, None).unwrap();
        std::fs::write(root.join("a/mine"), "keep\n").unwrap();
        let report = undo.apply().unwrap();
        assert_eq!(left(&report), ["a"]);
        assert_eq!(report.removed, [Path::new("a/b/new")]);
        assert_eq!(read(root.join("a/mine")), "keep\n");
        std::fs::remove_file(root.join("a/mine")).unwrap();
        std::fs::remove_dir(root.join("a")).unwrap();
        undo.apply().unwrap();
        assert_eq!(read(root.join("a")), "file\n");
    }

    #[test]
    fn keeps_files_that_were_ignored_before_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let write = |path: &str, text: &str| std::fs::write(root.join(path), text).unwrap();
        git(&root, None, &["init", "-q"], b"").unwrap();
        std::fs::create_dir(root.join("cache")).unwrap();
        std::fs::create_dir(root.join("logs")).unwrap();
        write(".gitignore", "/.env\n/cache/\n*.log\n");
        write(".env", "secret\n");
        write("cache/data", "slow to build\n");
        write("logs/old.log", "history\n");
        let quiet = ["config", "status.showUntrackedFiles", "no"];
        git(&root, None, &quiet, b"").unwrap();
        let before = snapshot(&root).unwrap();
        write(".gitignore", "# nothing\n");
        write("logs/new", "created\n");
        let mut undo = finish(before, None).unwrap();
        let report = undo.apply().unwrap();
        assert!(report.left.is_empty() && undo.is_empty());
        assert_eq!(report.restored, [Path::new(".gitignore")]);
        assert_eq!(report.removed, [Path::new("logs/new")]);
        assert_eq!(read(root.join(".env")), "secret\n");
        assert_eq!(read(root.join("cache/data")), "slow to build\n");
        assert_eq!(read(root.join("logs/old.log")), "history\n");
    }

    #[test]
    fn leaves_the_running_conversation_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join(".harn");
        git(&root, None, &["init", "-q"], b"").unwrap();
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::write(home.join("history.jsonl"), "first\n").unwrap();
        let before = snapshot(&root).unwrap();
        std::fs::write(home.join("history.jsonl"), "first\nsecond\n").unwrap();
        std::fs::write(home.join("sessions/new.jsonl"), "conversation\n").unwrap();
        std::fs::write(root.join("new"), "x").unwrap();
        let mut undo = finish(before, Some(&dir.path().join(".harn"))).unwrap();
        let report = undo.apply().unwrap();
        assert!(report.left.is_empty() && report.restored.is_empty());
        assert_eq!(report.removed, [Path::new("new")]);
        assert_eq!(read(home.join("history.jsonl")), "first\nsecond\n");
        assert_eq!(read(home.join("sessions/new.jsonl")), "conversation\n");
    }
}
