//! Append-only local conversation transcripts. A newline commits each record.
mod accounting;
mod discovery;
use crate::config::LockedFile;
use crate::{
    config::{harn_home, private_dir, private_file},
    message::{Block, Message, Role},
    provider::ModelRef,
};
pub(crate) use accounting::{Accounting, TurnMeta, reported_delta};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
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
    Message {
        message: Message,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        journaled: bool,
        #[serde(flatten)]
        meta: TurnMeta,
    },
    SystemPrompt {
        text: String,
    },
    /// The start of the freehand prompt, with the path of the context file in it.
    FreehandPrompt {
        text: String,
        context: PathBuf,
    },
    Usage {
        turn: crate::pricing::TurnUsage,
        /// The helper run that reported this cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper: Option<String>,
    },
    ModelChange {
        model: String,
    },
    Compaction {
        summary: String,
        replaced: usize,
    },
    ContextEdit(ContextEdit),
    ClaudeSession {
        id: String,
    },
    ToolStarted {
        id: String,
    },
    Title {
        title: String,
    },
    Mode {
        mode: String,
    },
}

#[derive(Debug)]
pub struct Session {
    pub path: PathBuf,
    pub header: Header,
    managed: bool,
    lease: Option<std::sync::Mutex<LockedFile>>,
}

#[derive(Debug)]
pub struct SessionInfo {
    pub session: Session,
    pub model: ModelRef,
    pub first_user_line: String,
    pub title: Option<String>,
}

impl SessionInfo {
    /// The latest title set with /rename, else the first prompt line.
    pub fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.first_user_line)
    }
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

fn legacy_slug(cwd: &Path) -> String {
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

pub(crate) fn slug(cwd: &Path) -> String {
    use sha2::{Digest, Sha256};
    let prefix: String = legacy_slug(cwd).chars().take(64).collect();
    let digest = Sha256::digest(cwd.as_os_str().as_encoded_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}-{hex}")
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn write_entry(file: &mut File, entry: &Entry) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(entry).map_err(io::Error::other)?;
    bytes.push(b'\n');
    file.write_all(&bytes)?;
    file.sync_data()
}

pub(crate) fn open_regular(path: &Path, append: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .append(append)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("session must be a regular file"));
    }
    Ok(file)
}

fn try_lock(file: &File) -> io::Result<()> {
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => io::Error::other("session is busy"),
        fs::TryLockError::Error(e) => e,
    })
}

fn read_header(reader: &mut impl BufRead) -> io::Result<Header> {
    let mut line = Vec::new();
    reader.take(64 * 1024).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Err(invalid("incomplete session header"));
    }
    let entry = serde_json::from_slice(&line).map_err(|_| invalid("invalid session header"))?;
    header(&[entry])
}

fn read_records(file: &File) -> io::Result<Vec<Entry>> {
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

pub(crate) fn replay_message(messages: &mut Vec<Message>, message: Message) {
    let result_only = |m: &Message| {
        m.role != Role::Assistant
            && !m.content.is_empty()
            && m.content
                .iter()
                .all(|b| matches!(b, Block::ToolResult { .. }))
    };
    if result_only(&message) {
        // A previously failed resume may already have appended user text after
        // the unanswered call. Keep the repaired results directly after their
        // assistant message in active context, without rewriting the JSONL.
        if let Some(index) = messages.iter().rposition(|m| m.role == Role::Assistant)
            && message.content.iter().all(|result| {
                matches!(result, Block::ToolResult { call_id, .. } if messages[index].content.iter().any(|call|
                    matches!(call, Block::ToolCall { id, .. } if id == call_id)))
            })
        {
            if let Some(next) = messages.get_mut(index + 1).filter(|m| result_only(m)) {
                next.content.extend(message.content);
            } else {
                messages.insert(index + 1, message);
            }
            return;
        }
    }
    messages.push(message);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", content = "data", rename_all = "snake_case")]
pub(crate) enum ContextEdit {
    Saved(usize, [u8; 32]),
    Replace(Vec<Message>),
    Restore,
}

#[derive(Default)]
pub(crate) struct ContextHistory {
    pub saved: Option<(usize, [u8; 32])>,
    pub backup: Option<(Vec<Message>, usize)>,
}

impl ContextHistory {
    pub fn record(
        &mut self,
        session: Option<&Session>,
        history: &mut Vec<Message>,
        change: ContextEdit,
    ) -> io::Result<()> {
        if let Some(s) = session {
            s.append(Entry::ContextEdit(change.clone()))?;
        }

        if let ContextEdit::Saved(len, hash) = change {
            self.saved = Some((len, hash));
            return Ok(());
        }
        if let Some((original, length)) = self.backup.take() {
            history.splice(..length, original);
        }
        if let ContextEdit::Replace(edited) = change {
            let length = edited.len();
            self.backup = Some((std::mem::replace(history, edited), length));
        }
        self.saved = None;
        Ok(())
    }
}

fn replay(entries: &[Entry], mut accounting: Option<&mut Accounting>) -> io::Result<Loaded> {
    let header = header(entries)?;
    let mut model = header.model.parse().map_err(io::Error::other)?;
    let mut messages = Vec::new();
    let mut claude = None;
    let mut context = ContextHistory::default();
    for entry in &entries[1..] {
        if let Some(state) = accounting.as_deref_mut() {
            state.observe(entry, &model, &header.created);
        }
        match entry {
            Entry::Message { message, .. } => {
                if message.role == Role::Assistant {
                    context.backup = None;
                }
                replay_message(&mut messages, message.clone());
            }
            Entry::ModelChange { model: next } => {
                model = next.parse().map_err(io::Error::other)?;
                claude = None;
            }
            Entry::Compaction { summary, .. } => {
                context = ContextHistory::default();
                messages = vec![summary_message(summary)];
                claude = None;
            }
            Entry::ContextEdit(change) => context.record(None, &mut messages, change.clone())?,
            Entry::ClaudeSession { id } => claude = Some(id.clone()),
            Entry::ToolStarted { .. }
            | Entry::SystemPrompt { .. }
            | Entry::FreehandPrompt { .. }
            | Entry::Usage { .. }
            | Entry::Title { .. }
            | Entry::Mode { .. } => {}
            Entry::Session(_) => return Err(invalid("duplicate session header")),
        }
    }
    if let Some(state) = accounting {
        state.context = context;
    }
    Ok((header, messages, model, claude))
}

pub(crate) fn run_id() -> String {
    let mut bytes = [0_u8; 8];
    if getrandom::fill(&mut bytes).is_ok() {
        format!("{:016x}", u64::from_ne_bytes(bytes))
    } else {
        format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        )
    }
}

impl Session {
    pub fn create(cwd: &Path, model: &ModelRef) -> io::Result<Self> {
        Self::create_at(&harn_home()?, cwd, model)
    }

    fn create_at(root: &Path, cwd: &Path, model: &ModelRef) -> io::Result<Self> {
        let dir = root.join("sessions").join(slug(cwd));
        private_dir(root)?;
        private_dir(&root.join("sessions"))?;
        private_dir(&dir)?;
        loop {
            let mut random = [0; 4];
            getrandom::fill(&mut random)
                .map_err(|_| io::Error::other("session randomness unavailable"))?;
            let id = format!("{:08x}", u32::from_ne_bytes(random));
            let created = timestamp(SystemTime::now());
            let path = dir.join(format!("{created}_{id}.jsonl"));
            let file = match OpenOptions::new()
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
            private_file(&file)?;
            file.lock()?;
            let mut writer = LockedFile(file);
            write_entry(&mut writer.0, &Entry::Session(header.clone()))?;
            return Ok(Self {
                path,
                header,
                managed: true,
                lease: None,
            });
        }
    }

    /// Keep a single writer from history repair through the last turn using that history.
    pub fn claim(&mut self) -> io::Result<()> {
        if self.lease.is_none() {
            self.lease = Some(std::sync::Mutex::new(self.locked_file()?));
        }
        Ok(())
    }

    pub fn load(&self) -> io::Result<Loaded> {
        self.with_file(|f| Self::load_locked(f, None))
    }

    pub(crate) fn load_accounted(&self) -> io::Result<(Loaded, Accounting)> {
        let mut state = Accounting::default();
        let loaded = self.with_file(|f| Self::load_locked(f, Some(&mut state)))?;
        Ok((loaded, state))
    }

    fn load_locked(file: &mut File, accounting: Option<&mut Accounting>) -> io::Result<Loaded> {
        file.rewind()?;
        let entries = read_records(file)?;
        let mut loaded = replay(&entries, accounting)?;
        let started: std::collections::HashSet<_> = entries
            .iter()
            .rev()
            .take_while(
                |e| !matches!(e, Entry::Message {message,..} if message.role == Role::Assistant),
            )
            .filter_map(|e| match e {
                Entry::ToolStarted { id } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let mut pending = crate::message::pending_tool_results(&loaded.1);
        let journaled = entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Message {
                    message, journaled, ..
                } if message.role == Role::Assistant => Some(*journaled),
                _ => None,
            })
            .unwrap_or(false);
        for block in &mut pending {
            if let Block::ToolResult {
                call_id, content, ..
            } = block
                && (!journaled || started.contains(call_id.as_str()))
            {
                *content = "[harn] outcome unknown after interruption; inspect current state before repeating".into();
            }
        }
        if !pending.is_empty() {
            let message = Message::new(Role::User, pending);
            Self::append_locked(
                file,
                Entry::Message {
                    journaled: false,
                    meta: Default::default(),
                    message: message.clone(),
                },
            )?;
            replay_message(&mut loaded.1, message);
        }
        Ok(loaded)
    }

    fn with_file<T>(&self, action: impl FnOnce(&mut File) -> io::Result<T>) -> io::Result<T> {
        if let Some(lease) = &self.lease {
            let mut lease = lease
                .lock()
                .map_err(|_| io::Error::other("session writer interrupted"))?;
            let meta = self.path.symlink_metadata()?;
            let held = lease.0.metadata()?;
            if meta.dev() != held.dev() || meta.ino() != held.ino() {
                return Err(invalid("session file replaced"));
            }
            return action(&mut lease.0);
        }
        action(&mut self.locked_file()?.0)
    }

    fn locked_file(&self) -> io::Result<LockedFile> {
        let file = open_regular(&self.path, true)?;
        try_lock(&file)?;
        let writer = LockedFile(file);
        let file = &writer.0;
        let current = read_header(&mut BufReader::new(file))?;
        if current.id != self.header.id {
            return Err(invalid("session identity changed"));
        }
        if self.managed {
            if file.metadata()?.nlink() != 1 {
                return Err(invalid(
                    "managed session must have a single directory entry",
                ));
            }
            private_file(file)?;
        }
        Ok(writer)
    }

    fn append(&self, entry: Entry) -> io::Result<()> {
        self.with_file(|file| Self::append_locked(file, entry))
    }

    fn append_locked(file: &mut File, entry: Entry) -> io::Result<()> {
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
        if let Err(e) = write_entry(file, &entry) {
            file.set_len(end)?;
            file.sync_data()?;
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn tool_started(&self, id: &str) -> io::Result<()> {
        self.append(Entry::ToolStarted { id: id.into() })
    }

    pub fn append_message(&self, message: &Message) -> io::Result<()> {
        let timestamp = (message.role == Role::Assistant).then(|| timestamp(SystemTime::now()));
        self.append_turn(
            message,
            TurnMeta {
                timestamp,
                ..Default::default()
            },
        )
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

    /// Record the runtime mode so resume can restore it.
    pub fn append_mode(&self, freehand: bool) -> io::Result<()> {
        self.append(Entry::Mode {
            mode: if freehand { "freehand" } else { "tools" }.into(),
        })
    }

    /// The last recorded runtime mode: Some(true) for freehand. Transcripts with
    /// context edits but no mode record came from freehand sessions.
    pub fn recorded_mode(&self) -> io::Result<Option<bool>> {
        Ok(self.load_accounted()?.1.freehand)
    }

    pub fn set_title(&self, title: &str) -> io::Result<()> {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return Err(invalid("title must not be empty"));
        }
        self.append(Entry::Title {
            title: title.chars().take(120).collect(),
        })
    }

    /// Delete a managed transcript and its sidecar files, unless a writer holds it.
    pub fn remove(self) -> io::Result<()> {
        if !self.managed {
            return Err(invalid(
                "only sessions stored under HARN_HOME can be removed",
            ));
        }
        // Hold the writer lock until the file is gone. It needs no write access.
        let _lock = match &self.lease {
            Some(_) => None,
            None => {
                let file = open_regular(&self.path, false)?;
                try_lock(&file)?;
                Some(LockedFile(file))
            }
        };
        fs::remove_file(&self.path)?;
        let context = format!("{}.context.json", self.header.id);
        for path in [self.path.with_file_name(context), self.helpers_file()] {
            match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
