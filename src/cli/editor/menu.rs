//! The list under the prompt: slash commands, or project files after `@`.
use super::view::{Line, cut, text_width};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{Receiver, TryRecvError, channel},
};

/// Rows shown at once.
const ROWS: usize = 6;
/// Files kept for one search; the list scrolls through them.
const FOUND: usize = 50;
/// Entries visited outside git.
const WALK: usize = 20_000;

pub(super) struct Menu {
    /// Where the completed text starts in the prompt.
    pub start: usize,
    pub files: bool,
    /// Name and description.
    pub items: Vec<(String, String)>,
    pub index: usize,
    /// Set once the arrows chose an entry.
    pub moved: bool,
}

impl Menu {
    pub(super) fn step(&mut self, down: bool) {
        let count = self.items.len();
        self.index = (self.index + if down { 1 } else { count - 1 }) % count;
        self.moved = true;
    }

    pub(super) fn chosen(&self) -> &str {
        &self.items[self.index].0
    }

    pub(super) fn lines(&self, width: usize) -> Vec<Line> {
        let columns = width.saturating_sub(3).max(1);
        let names = self.items.iter().map(|(name, _)| text_width(name)).max();
        let names = names.unwrap_or(0).min(if self.files {
            columns
        } else {
            (columns / 2).max(12)
        });
        let top = (self.index + 1).saturating_sub(ROWS);
        let entries = self.items.iter().enumerate().skip(top).take(ROWS);
        entries
            .map(|(i, (name, about))| {
                let mut line = if self.files {
                    cut_start(name, names)
                } else {
                    cut(name, names)
                };
                if !about.is_empty() {
                    line.push_str(&" ".repeat(names.saturating_sub(text_width(&line)) + 2));
                    line.push_str(about);
                }
                let (mark, style) = match i == self.index {
                    true => ("❯", "\x1b[1m"),
                    false => (" ", "\x1b[2m"),
                };
                (format!("{mark} {}", cut(&line, columns)), style)
            })
            .collect()
    }
}

/// Keep the end of a long path: the file name says most.
fn cut_start(path: &str, columns: usize) -> String {
    if text_width(path) <= columns {
        return path.to_owned();
    }
    let mut kept = path;
    while text_width(kept) + 1 > columns {
        let mut chars = kept.chars();
        if chars.next().is_none() {
            break;
        }
        kept = chars.as_str();
    }
    format!("…{kept}")
}

/// The project's files, read in the background the first time a prompt needs them.
#[derive(Default)]
pub(in crate::cli) struct Files {
    cwd: Option<PathBuf>,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Unread,
    Reading(Receiver<Vec<String>>),
    Read(Vec<String>),
}

impl Files {
    pub(in crate::cli) fn new(cwd: PathBuf) -> Self {
        Self {
            cwd: Some(cwd),
            state: State::Unread,
        }
    }

    #[cfg(test)]
    pub(super) fn known(paths: &[&str]) -> Self {
        Self {
            cwd: None,
            state: State::Read(paths.iter().map(|p| p.to_string()).collect()),
        }
    }

    /// The best matches for `query`, or `None` while the list is being read.
    pub(super) fn search(&mut self, query: &str) -> Option<Vec<String>> {
        if let (State::Unread, Some(cwd)) = (&self.state, self.cwd.clone()) {
            let (send, receive) = channel();
            std::thread::spawn(move || send.send(list(&cwd)));
            self.state = State::Reading(receive);
        }
        if let State::Reading(receive) = &self.state {
            self.state = State::Read(match receive.try_recv() {
                Ok(paths) => paths,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Vec::new(),
            });
        }
        let State::Read(paths) = &self.state else {
            return Some(Vec::new());
        };
        let mut found: Vec<_> = paths
            .iter()
            .filter_map(|path| Some((rank(path, query.as_bytes())?, path)))
            .collect();
        if found.len() > FOUND {
            found.select_nth_unstable(FOUND);
            found.truncate(FOUND);
        }
        found.sort_unstable();
        // Git still lists tracked files that were deleted.
        let there = |path: &str| match &self.cwd {
            Some(cwd) => cwd.join(path).symlink_metadata().is_ok(),
            None => true,
        };
        Some(
            found
                .into_iter()
                .filter(|(_, path)| there(path))
                .map(|(_, path)| path.clone())
                .collect(),
        )
    }
}

/// Smaller is better: matches in the file name first, then in the path; close letters
/// before scattered ones, short paths before long ones.
fn rank(path: &str, query: &[u8]) -> Option<(u8, usize, usize)> {
    let name = &path[path.rfind('/').map_or(0, |i| i + 1)..];
    let within = |text: &str| {
        text.as_bytes()
            .windows(query.len().max(1))
            .position(|w| w.eq_ignore_ascii_case(query))
    };
    let (tier, span) = if let Some(at) = within(name) {
        (u8::from(at > 0), 0)
    } else if let Some(span) = scattered(name.as_bytes(), query) {
        (2, span)
    } else if within(path).is_some() {
        (3, 0)
    } else {
        (4, scattered(path.as_bytes(), query)?)
    };
    Some((tier, span, path.len()))
}

/// Length of the stretch of `text` that holds the letters of `query` in order.
fn scattered(text: &[u8], query: &[u8]) -> Option<usize> {
    let mut left = query.iter();
    let mut wanted = left.next()?;
    let end = text.iter().position(|b| {
        if !b.eq_ignore_ascii_case(wanted) {
            return false;
        }
        match left.next() {
            Some(next) => {
                wanted = next;
                false
            }
            None => true,
        }
    })?;
    // Walk back from the last letter to find the tightest start.
    let mut left = query.iter().rev();
    let mut wanted = left.next()?;
    for start in (0..=end).rev() {
        if text[start].eq_ignore_ascii_case(wanted) {
            match left.next() {
                Some(next) => wanted = next,
                None => return Some(end + 1 - start),
            }
        }
    }
    None
}

/// Tracked and untracked files that git does not ignore, or a bounded walk outside git.
fn list(cwd: &Path) -> Vec<String> {
    let git = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others"])
        .arg("--exclude-standard")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let mut paths: Vec<String> = match git {
        Ok(out) if out.status.success() => out
            .stdout
            .split(|b| *b == 0)
            .filter_map(|path| std::str::from_utf8(path).ok())
            .map(|path| path.trim_end_matches('/').to_owned())
            .collect(),
        _ => walk(cwd),
    };
    paths.retain(|path| !path.is_empty() && !path.contains(char::is_control));
    // An unmerged file has one entry per version.
    paths.dedup();
    paths
}

/// Files below `root`, nearest first, without hidden folders and links to folders.
fn walk(root: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    let mut folders = VecDeque::from([PathBuf::new()]);
    let mut left = WALK;
    while let Some(folder) = folders.pop_front() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            if left == 0 {
                return paths;
            }
            left -= 1;
            let path = folder.join(entry.file_name());
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if !entry.file_name().as_encoded_bytes().starts_with(b".") {
                        folders.push_back(path);
                    }
                }
                Ok(_) => paths.extend(path.to_str().map(String::from)),
                Err(_) => {}
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_match_first_and_letters_may_be_scattered() {
        let mut files = Files::known(&[
            "docs/tty/readme.md",
            "src/cli/editor.rs",
            "src/cli/editor/tty.rs",
            "src/pretty.rs",
            "tests/cli.rs",
        ]);
        let mut first = |query: &str| files.search(query).unwrap();
        assert_eq!(first("edtty"), ["src/cli/editor/tty.rs"]);
        assert_eq!(
            first("tty"),
            [
                "src/cli/editor/tty.rs",
                "src/pretty.rs",
                "docs/tty/readme.md"
            ]
        );
        assert_eq!(first("CLI")[0], "tests/cli.rs");
        assert_eq!(first("src/cli/editor.rs")[0], "src/cli/editor.rs");
        assert!(first("zzz").is_empty());
    }

    #[test]
    fn lists_what_git_does_not_ignore_and_walks_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        for path in ["a b.txt", "src/é.rs", ".hidden/x", "out/o", ".gitignore"] {
            write(path);
        }
        std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();
        let mut found = list(dir.path());
        found.sort();
        assert_eq!(
            found,
            [".gitignore", "a b.txt", "loop", "out/o", "src/é.rs"]
        );

        std::fs::write(dir.path().join(".gitignore"), "/out/\n/loop\n").unwrap();
        let git = |args: &[&str]| {
            let mut command = Command::new("git");
            assert!(
                command
                    .args(args)
                    .current_dir(&dir)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q"]);
        git(&["add", "a b.txt"]);
        let mut found = list(dir.path());
        found.sort();
        assert_eq!(found, [".gitignore", ".hidden/x", "a b.txt", "src/é.rs"]);

        // A tracked file that is gone is not offered.
        let mut files = Files::new(dir.path().into());
        std::fs::remove_file(dir.path().join("a b.txt")).unwrap();
        while files.search("b").is_none() {
            std::thread::yield_now();
        }
        assert!(files.search("a b").unwrap().is_empty());
    }

    #[test]
    fn long_entries_keep_the_part_that_matters() {
        let menu = |files, items: &[(&str, &str)]| Menu {
            start: 0,
            files,
            items: items
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            index: 0,
            moved: false,
        };
        let lines = menu(true, &[("a/very/long/folder/name.rs", "")]).lines(20);
        assert_eq!(lines[0].0, "❯ …g/folder/name.rs");
        let lines = menu(false, &[("/undo", "Restore files"), ("/x", "Y")]).lines(20);
        assert_eq!(lines[0].0, "❯ /undo  Restore f…");
        assert_eq!(lines[1].0, "  /x     Y");
        let mut many = menu(false, &[("/a", ""); 9]);
        assert_eq!(many.lines(20).len(), 6);
        many.step(false);
        assert_eq!(many.index, 8);
        assert!(many.lines(20)[5].0.starts_with('❯'));
        many.step(true);
        assert_eq!(many.index, 0);
    }
}
