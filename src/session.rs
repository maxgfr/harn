//! Append-only local conversation transcripts. A newline commits each record.
use crate::{
    config::harn_home,
    message::{Block, Message, Role},
    provider::ModelRef,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Header {
    pub version: u32,
    pub id: String,
    pub cwd: PathBuf,
    pub created: String,
    pub model: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Entry {
    Session(Header),
    Message { message: Message },
    ModelChange { model: String },
    Compaction { summary: String, replaced: usize },
    ClaudeSession { id: String },
}

#[derive(Debug, Clone)]
pub struct Session {
    pub path: PathBuf,
    pub header: Header,
}

#[derive(Debug)]
pub struct SessionInfo {
    pub session: Session,
    pub model: ModelRef,
    pub first_user_line: String,
}

pub type Loaded = (Header, Vec<Message>, ModelRef, Option<String>);

pub fn timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Gregorian calendar conversion, using 400-year cycles.
    let days = (seconds / 86400) as i64 + 719468;
    let era = days / 146097;
    let doe = days % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = era * 400 + yoe + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn slug(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn write_entry(file: &mut File, entry: &Entry) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(entry).map_err(io::Error::other)?;
    bytes.push(b'\n');
    file.write_all(&bytes)?;
    file.flush()
}

fn records(path: &Path) -> io::Result<Vec<Entry>> {
    let file = File::open(path)?;
    file.lock_shared()?;
    let mut reader = BufReader::new(file);
    let mut entries = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
            break;
        }
        entries.push(serde_json::from_slice(&line).map_err(|_| invalid("invalid session record"))?);
    }
    Ok(entries)
}

fn header(entries: &[Entry]) -> io::Result<Header> {
    match entries.first() {
        Some(Entry::Session(h)) if h.version == 1 => Ok(h.clone()),
        _ => Err(invalid("missing or unsupported session header")),
    }
}

pub(crate) fn summary_message(summary: &str) -> Message {
    Message::text(
        Role::User,
        format!("[harn] Summary of earlier conversation:\n{summary}"),
    )
}

fn replay(entries: &[Entry]) -> io::Result<Loaded> {
    let header = header(entries)?;
    let mut model = header.model.parse().map_err(io::Error::other)?;
    let mut messages = Vec::new();
    let mut claude = None;
    for entry in &entries[1..] {
        match entry {
            Entry::Message { message } => messages.push(message.clone()),
            Entry::ModelChange { model: next } => {
                model = next.parse().map_err(io::Error::other)?;
                claude = None;
            }
            Entry::Compaction { summary, .. } => {
                messages = vec![summary_message(summary)];
                claude = None;
            }
            Entry::ClaudeSession { id } => claude = Some(id.clone()),
            Entry::Session(_) => return Err(invalid("duplicate session header")),
        }
    }
    Ok((header, messages, model, claude))
}

fn paths(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| entry.map(|e| e.path())).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}

fn is_session(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl") && path.is_file()
}

impl Session {
    pub fn create(cwd: &Path, model: &ModelRef) -> io::Result<Self> {
        Self::create_at(&harn_home(), cwd, model)
    }

    fn create_at(root: &Path, cwd: &Path, model: &ModelRef) -> io::Result<Self> {
        let dir = root.join("sessions").join(slug(cwd));
        fs::create_dir_all(&dir)?;
        loop {
            let mut random = [0; 4];
            getrandom::fill(&mut random)
                .map_err(|_| io::Error::other("session randomness unavailable"))?;
            let id = format!("{:08x}", u32::from_ne_bytes(random));
            let created = timestamp(SystemTime::now());
            let path = dir.join(format!("{created}_{id}.jsonl"));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let header = Header {
                version: 1,
                id,
                cwd: cwd.into(),
                created,
                model: model.to_string(),
            };
            file.lock()?;
            write_entry(&mut file, &Entry::Session(header.clone()))?;
            return Ok(Self { path, header });
        }
    }

    pub fn open(id_or_path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_at(&harn_home(), id_or_path.as_ref())
    }

    fn open_at(root: &Path, id_or_path: &Path) -> io::Result<Self> {
        if id_or_path.is_file() {
            return Self::from_path(id_or_path.into());
        }
        let prefix = id_or_path.to_string_lossy();
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "session not found"));
        }
        let mut matches = Vec::new();
        for dir in paths(&root.join("sessions"))?
            .into_iter()
            .filter(|p| p.is_dir())
        {
            for path in paths(&dir)?.into_iter().filter(|p| is_session(p)) {
                if path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.rsplit_once('_'))
                    .is_some_and(|(_, id)| id.starts_with(prefix.as_ref()))
                {
                    matches.push(path);
                }
            }
        }
        match matches.len() {
            0 => Err(io::Error::new(io::ErrorKind::NotFound, "session not found")),
            1 => Self::from_path(matches.remove(0)),
            _ => Err(io::Error::other(
                "ambiguous session ID; specify a longer prefix",
            )),
        }
    }

    fn from_path(path: PathBuf) -> io::Result<Self> {
        let header = header(&records(&path)?)?;
        Ok(Self { path, header })
    }

    pub fn list(cwd: &Path) -> io::Result<Vec<SessionInfo>> {
        Self::list_at(&harn_home(), cwd)
    }

    fn list_at(root: &Path, cwd: &Path) -> io::Result<Vec<SessionInfo>> {
        let mut list = Vec::new();
        for path in paths(&root.join("sessions").join(slug(cwd)))?
            .into_iter()
            .filter(|p| is_session(p))
        {
            let entries = records(&path)?;
            if entries.is_empty() {
                continue;
            }
            let (header, _, model, _) = replay(&entries)?;
            if header.cwd != cwd {
                continue;
            }
            let first_user_line = entries
                .iter()
                .find_map(|entry| match entry {
                    Entry::Message { message } if message.role == Role::User => {
                        message.content.iter().find_map(|b| match b {
                            Block::Text { text } => {
                                Some(text.lines().next().unwrap_or("").chars().take(60).collect())
                            }
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .unwrap_or_default();
            let modified = fs::metadata(&path)?.modified()?;
            list.push((
                modified,
                SessionInfo {
                    session: Self { path, header },
                    model,
                    first_user_line,
                },
            ));
        }
        list.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.session.path.cmp(&a.1.session.path))
        });
        Ok(list.into_iter().map(|(_, info)| info).collect())
    }

    pub fn latest_for(cwd: &Path) -> io::Result<Option<Self>> {
        Ok(Self::list(cwd)?.into_iter().next().map(|info| info.session))
    }

    pub fn load(&self) -> io::Result<Loaded> {
        replay(&records(&self.path)?)
    }

    fn append(&self, entry: Entry) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(&self.path)?;
        file.lock()?;
        // Remove just an uncommitted final record before adding another.
        let mut end = file.seek(SeekFrom::End(0))?;
        let original_end = end;
        let mut chunk = [0u8; 4096];
        while end > 0 {
            let size = end.min(chunk.len() as u64) as usize;
            file.seek(SeekFrom::Start(end - size as u64))?;
            file.read_exact(&mut chunk[..size])?;
            if let Some(i) = chunk[..size].iter().rposition(|b| *b == b'\n') {
                end = end - size as u64 + i as u64 + 1;
                break;
            }
            end -= size as u64;
        }
        if end == 0 {
            return Err(invalid("missing session header"));
        }
        if end != original_end {
            file.set_len(end)?;
        }
        write_entry(&mut file, &entry)
    }

    pub fn append_message(&self, message: &Message) -> io::Result<()> {
        self.append(Entry::Message {
            message: message.clone(),
        })
    }

    pub fn append_model_change(&self, model: &ModelRef) -> io::Result<()> {
        self.append(Entry::ModelChange {
            model: model.to_string(),
        })
    }

    pub fn append_compaction(&self, summary: &str, replaced: usize) -> io::Result<()> {
        self.append(Entry::Compaction {
            summary: summary.into(),
            replaced,
        })
    }

    pub fn append_claude_session(&self, id: &str) -> io::Result<()> {
        self.append(Entry::ClaudeSession { id: id.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn utc_timestamp() {
        assert_eq!(timestamp(UNIX_EPOCH), "19700101T000000");
        assert_eq!(
            timestamp(UNIX_EPOCH + Duration::from_secs(1709210096)),
            "20240229T123456"
        );
    }

    #[test]
    fn round_trip_and_repair() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("a/b");
        let model = "anthropic/test".parse().unwrap();
        let s = Session::create_at(root.path(), &cwd, &model).unwrap();
        let msg = Message::text(Role::User, "hello\nworld");
        s.append_message(&msg).unwrap();
        s.append_claude_session("abc").unwrap();
        let mut file = OpenOptions::new().append(true).open(&s.path).unwrap();
        file.write_all(b"{\"type\":\"mess").unwrap();
        let (_, msgs, loaded_model, claude) = s.load().unwrap();
        assert_eq!(msgs, vec![msg]);
        assert_eq!(loaded_model, model);
        assert_eq!(claude.as_deref(), Some("abc"));
        let next = "openai/test".parse().unwrap();
        s.append_model_change(&next).unwrap();
        s.append_compaction("summary", 1).unwrap();
        let (_, msgs, loaded_model, claude) = s.load().unwrap();
        assert_eq!(msgs, vec![summary_message("summary")]);
        assert_eq!(loaded_model, next);
        assert_eq!(claude, None);
        assert_eq!(
            Session::open_at(root.path(), Path::new(&s.header.id[..6]))
                .unwrap()
                .path,
            s.path
        );
        let second = Session::create_at(root.path(), &cwd, &next).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        second
            .append_message(&Message::text(Role::User, "latest"))
            .unwrap();
        let list = Session::list_at(root.path(), &cwd).unwrap();
        assert_eq!(list[0].session.path, second.path);
        assert_eq!(list[1].first_user_line, "hello");
    }
}
