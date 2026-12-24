//! Accepted CLI prompts, stored independently of conversation transcripts.
use crate::config::{locked, private_dir, private_file};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 2000;
const KEEP: usize = 1000;

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub ts: u64,
    pub cwd: PathBuf,
    pub session: Option<String>,
    pub model: String,
    pub text: String,
}

#[derive(Clone)]
pub struct History {
    home: PathBuf,
}

fn open_history(path: &Path, append: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .append(append)
        .create(append)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::other(
            "prompt history must be a regular file with one link",
        ));
    }
    Ok(file)
}

impl History {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }

    pub(crate) fn record(
        &self,
        cwd: &Path,
        session: Option<&str>,
        model: String,
        text: &str,
    ) -> io::Result<()> {
        private_dir(&self.home)?;
        let _lock = locked(&self.home.join("history.lock"), true)?;
        let path = self.home.join("history.jsonl");
        let mut file = open_history(&path, true)?;
        private_file(&file)?;
        let mut entry = serde_json::to_vec(&Entry {
            ts: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            cwd: cwd.into(),
            session: session.map(str::to_owned),
            model,
            text: text.into(),
        })?;
        entry.push(b'\n');

        // Newline commits an entry. Discard a partial write from an interrupted process.
        let mut reader = BufReader::new(&file);
        let mut line = Vec::new();
        let mut ends = Vec::new();
        let mut end = 0;
        while reader.read_until(b'\n', &mut line)? > 0 {
            if !line.ends_with(b"\n") {
                file.set_len(end)?;
                break;
            }
            end += line.len() as u64;
            ends.push(end);
            line.clear();
        }
        if ends.len() < LIMIT {
            file.write_all(&entry)?;
            return file.sync_data();
        }

        // All operations lock the stable sibling, including across this rename.
        let mut tmp = tempfile::NamedTempFile::new_in(&self.home)?;
        private_file(tmp.as_file())?;
        file.seek(SeekFrom::Start(ends[ends.len() - KEEP]))?;
        io::copy(&mut file, &mut tmp)?;
        tmp.write_all(&entry)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        File::open(&self.home)?.sync_all()
    }

    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        let path = self.home.join("history.jsonl");
        if !path.try_exists()? {
            return Ok(vec![]);
        }
        let _lock = locked(&self.home.join("history.lock"), false)?;
        let file = match open_history(&path, false) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let mut reader = BufReader::new(file);
        let mut entries = Vec::new();
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            // The file may be edited by hand: a line that is no entry is left out.
            entries.extend(serde_json::from_slice::<Entry>(&line));
            line.clear();
        }
        Ok(entries)
    }

    pub fn recall(&self, cwd: &Path) -> io::Result<Vec<String>> {
        let (local, global): (Vec<_>, _) = self
            .entries()?
            .into_iter()
            .rev()
            .partition(|e| e.cwd == cwd);
        let mut seen = HashSet::new();
        Ok(local
            .into_iter()
            .chain(global)
            .map(|e| e.text)
            .filter(|text| seen.insert(text.clone()))
            .collect())
    }

    pub fn clear(&self) -> io::Result<()> {
        if !self.home.try_exists()? {
            return Ok(());
        }
        let _lock = locked(&self.home.join("history.lock"), true)?;
        match fs::remove_file(self.home.join("history.jsonl")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::{MetadataExt, PermissionsExt},
        sync::Barrier,
        thread,
    };

    #[test]
    fn concurrent_append_and_rotation_keep_whole_private_entries() {
        let home = tempfile::tempdir().unwrap();
        let store = History::new(home.path().into());
        let path = home.path().join("history.jsonl");
        let cwd = Path::new("/project");
        store
            .record(cwd, Some("abcdef"), "test/model".into(), "0")
            .unwrap();
        let original = fs::metadata(&path).unwrap();
        assert_eq!(original.permissions().mode() & 0o777, 0o600);
        // Seed the file just below the cap, then contend for its last slot.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        let mut entry = store.entries().unwrap().pop().unwrap();
        for n in 1..LIMIT - 1 {
            entry.text = n.to_string();
            serde_json::to_writer(&mut file, &entry).unwrap();
            writeln!(file).unwrap();
        }
        let barrier = Barrier::new(8);
        thread::scope(|scope| {
            for n in 0..8 {
                let (store, barrier) = (&store, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    store
                        .record(cwd, None, "test/model".into(), &format!("new\n{n}"))
                        .unwrap();
                });
            }
        });
        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), KEEP + 6);
        assert_eq!(entries[0].text, "1001");
        assert_eq!(entries[KEEP - 3].text, "1998");
        let tail: HashSet<_> = entries
            .iter()
            .rev()
            .take(8)
            .map(|e| e.text.clone())
            .collect();
        assert_eq!(tail, (0..8).map(|n| format!("new\n{n}")).collect());
        let rotated = fs::metadata(&path).unwrap();
        assert_ne!(original.ino(), rotated.ino());
        assert_eq!(rotated.permissions().mode() & 0o777, 0o600);
        store.clear().unwrap();
        assert!(!path.exists());
        assert!(store.entries().unwrap().is_empty());
    }

    #[test]
    fn history_append_leaves_an_existing_linked_file_alone() {
        let home = tempfile::tempdir().unwrap();
        let other = home.path().join("other");
        fs::write(&other, "unchanged").unwrap();
        fs::hard_link(&other, home.path().join("history.jsonl")).unwrap();
        let history = History::new(home.path().into());
        assert!(
            history
                .record(home.path(), None, "test/m".into(), "prompt")
                .is_err()
        );
        assert_eq!(fs::read(other).unwrap(), b"unchanged");
    }

    #[test]
    fn repairs_interrupted_append_and_prioritizes_unique_local_prompts() {
        let home = tempfile::tempdir().unwrap();
        let store = History::new(home.path().into());
        for (dir, text) in [
            ("/b", "global"),
            ("/a", "local"),
            ("/a", "new"),
            ("/b", "local"),
        ] {
            store
                .record(Path::new(dir), None, "test/m".into(), text)
                .unwrap();
        }
        let mut file = OpenOptions::new()
            .append(true)
            .open(home.path().join("history.jsonl"))
            .unwrap();
        file.write_all(b"{\"text\":").unwrap();
        assert_eq!(store.entries().unwrap().len(), 4);
        store
            .record(Path::new("/b"), None, "test/m".into(), "latest global")
            .unwrap();
        assert_eq!(
            store.recall(Path::new("/a")).unwrap(),
            ["new", "local", "latest global", "global"]
        );
    }

    #[test]
    fn a_line_that_is_not_an_entry_hides_only_itself() {
        let home = tempfile::tempdir().unwrap();
        let store = History::new(home.path().into());
        let record = |text: &str| {
            store
                .record(Path::new("/a"), None, "test/m".into(), text)
                .unwrap()
        };
        record("first");
        let mut file = OpenOptions::new()
            .append(true)
            .open(home.path().join("history.jsonl"))
            .unwrap();
        file.write_all(b"\nnot an entry\n").unwrap();
        record("last");
        assert_eq!(store.recall(Path::new("/a")).unwrap(), ["last", "first"]);
    }
}
