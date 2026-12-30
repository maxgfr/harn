use super::*;
use crate::session::ContextEdit;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Instant;

type Result<T> = std::result::Result<T, ProviderError>;

pub(super) struct Freehand {
    pub(super) paths: Vec<PathBuf>, // Editable file first, persistent copy second when sandboxed.
    _temp: Option<tempfile::TempDir>,
    pub(super) estimate: Option<(usize, u64)>,
    started: Instant,
    pub(super) status: Option<u64>,
    // The turn of the current prompt that produced `status`.
    pub(super) turn: usize,
}

#[derive(Serialize, Deserialize)]
struct Document<T> {
    messages: T,
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Message>> {
    let doc: Document<Vec<Message>> = serde_json::from_slice(bytes)?;
    let mut pending = HashSet::new();
    for m in &doc.messages {
        let assistant = m.role == Role::Assistant;
        if assistant && !pending.is_empty() {
            break;
        }
        for b in &m.content {
            let valid = match b {
                Block::ToolCall { id, .. } => assistant && !id.is_empty() && pending.insert(id),
                Block::ToolResult { call_id, .. } => !assistant && pending.remove(call_id),
                _ => assistant || pending.is_empty(),
            };
            if !valid {
                return Err(io::Error::other("unmatched tool call or result"));
            }
        }
    }
    if !pending.is_empty() {
        return Err(io::Error::other("missing tool result"));
    }
    Ok(doc.messages)
}

impl Freehand {
    fn open(agent: &Agent) -> io::Result<Self> {
        let id = &agent.session_id;
        if Path::new(id).file_name() != Some(id.as_ref()) {
            return Err(io::Error::other("invalid session ID"));
        }
        let name = format!("{id}.context.json");
        let mut paths = Vec::new();
        let mut temp = None;
        if agent.session.is_none() || agent.tool_ctx.sandbox.is_some() {
            let dir = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()?;
            paths.push(dir.path().join(&name));
            temp = Some(dir);
        }
        if let Some(s) = &agent.session {
            paths.push(std::path::absolute(&s.path)?.with_file_name(name));
        }
        Ok(Self {
            paths,
            _temp: temp,
            estimate: None,
            started: Instant::now(),
            status: None,
            turn: 0,
        })
    }

    fn save(&self, messages: &[Message]) -> io::Result<ContextEdit> {
        let bytes = serde_json::to_vec_pretty(&Document { messages })?;
        let hash = Sha256::digest(&bytes).into();
        for path in &self.paths {
            if let Err(e) = crate::config::atomic_write(path, |w| w.write_all(&bytes)) {
                // A copy newer than the recorded hash would look like an edit.
                for path in &self.paths {
                    let _ = std::fs::remove_file(path);
                }
                return Err(e);
            }
        }
        Ok(ContextEdit::Saved(messages.len(), hash))
    }

    fn edited(&self, hash: [u8; 32]) -> io::Result<Option<Vec<u8>>> {
        for path in &self.paths {
            let mut bytes = vec![];
            match crate::session::open_regular(path, false) {
                Ok(mut file) => file.read_to_end(&mut bytes)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if <[u8; 32]>::from(Sha256::digest(&bytes)) != hash {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }
}

impl Agent {
    /// Select the bash-only native runtime and its editable context.
    pub fn set_freehand(&mut self, enabled: bool) -> Result<()> {
        let enabled = enabled && matches!(self.backend, Backend::Native(_));
        if let Backend::Native(p) = &mut self.backend {
            p.automatic_cache(enabled);
        }
        if enabled != self.freehand.is_some() {
            self.freehand = enabled
                .then(|| Freehand::open(self))
                .transpose()
                .map_err(storage_error)?;
            self.tool_ctx.freehand = enabled;
        }
        if let (Some(s), Backend::Native(_)) = (&self.session, &self.backend)
            && self.recorded_mode != Some(enabled)
        {
            s.append_mode(enabled).map_err(storage_error)?;
            self.recorded_mode = Some(enabled);
        }
        Ok(())
    }

    pub(super) fn sync_context(&mut self) -> io::Result<()> {
        let Some(f) = &mut self.freehand else {
            return Ok(());
        };
        let (messages, session) = (&mut self.messages, &self.session);
        let state = &mut self.context_history;
        let mut dirty = f.status.is_some() || state.saved.is_none() || !f.paths[0].try_exists()?;
        if let Some((length, hash)) = state.saved
            && let Some(tail) = messages.get(length..)
            && let Some(bytes) = f.edited(hash)?
        {
            match parse(&bytes) {
                // Written by harn, which was stopped before it could record the hash.
                Ok(own) if own.len() >= length && messages.starts_with(&own) => {}
                Ok(mut edited) => {
                    drop_stale_arguments(&mut edited);
                    let count = edited.len();
                    edited.extend_from_slice(tail);
                    let note =
                        format!("[harn] loaded your edited context ({length} -> {count} messages)");
                    edited.push(Message::text(Role::User, note));
                    let change = ContextEdit::Replace(edited);
                    state.record(session.as_ref(), messages, change)?;
                    f.estimate = None;
                }
                Err(reason) => {
                    let note = format!("[harn] ignored invalid context edit ({reason:.200})");
                    append_user(messages, session, note)?;
                }
            }
            dirty = true;
        }
        if let Some(tokens) = f.status.take() {
            let mut total = Usage::default();
            for turn in &self.meter.turns {
                total += turn.usage.unwrap_or_default();
            }
            let window = self.meter.prices.window(&self.model).filter(|n| *n > 0);
            let window = window.map_or(String::new(), |n| {
                let percent = 100.0 * tokens as f64 / n as f64;
                format!(" / {n} tokens ({percent:.0}%)")
            });
            let window = if window.is_empty() {
                " tokens".into()
            } else {
                window
            };
            let spent = self.meter.session_cost();
            let cost = spent.map_or(String::new(), |n| format!(" | ≈${n:.4}"));
            let turn = self.meter.turns.len();
            let elapsed = f.started.elapsed().as_secs_f64() / 60.0;
            let (input, cached, output) = (total.total_input(), total.cache_read, total.output);
            let mut line = format!(
                "[harn] turn {turn} | context {tokens}{window} | total in {input} (cached {cached}) out {output}{cost} | {elapsed:.1} min elapsed"
            );
            // Limits the model can plan around: what remains, never a cut-off.
            if let (Some(limit), Some(spent)) = (self.meter.max_cost_usd, spent) {
                let left = (limit - spent).max(0.0);
                line.push_str(&format!(" | budget ≈${left:.2} of ${limit:.2} left"));
            }
            if self.turn_limit_set {
                let left = self.max_turns.saturating_sub(f.turn);
                line.push_str(&format!(" | {left} of {} turns left", self.max_turns));
            }
            append_user(messages, session, line)?;
        }
        if dirty {
            state.record(session.as_ref(), messages, f.save(messages)?)?;
        }
        Ok(())
    }

    pub(super) fn next_response(
        &mut self,
        req: &mut Request,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<Message> {
        self.take_steering()?;
        self.sync_context().map_err(storage_error)?;
        let Some(f) = &self.freehand else {
            return self.stream_request(req, on);
        };
        let window = self.meter.prices.window(&self.model);
        let mut overflow = window.is_some_and(|w| {
            let prefix = req.system.len().div_ceil(4) as u64 + tokens(&req.tools);
            let (start, base) = f
                .estimate
                .filter(|(i, _)| *i <= self.messages.len())
                .unwrap_or((0, prefix));
            base.saturating_add(history_tokens(&self.messages[start..], &self.model)) > w
        });
        let mut compacted = false;
        loop {
            if overflow {
                let images = unseen_images(&self.messages);
                let request = self.current_request();
                self.compact_inner("Retain the task and progress.", true, on)?;
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(ProviderError::new("cancelled"));
                }
                let mut text = COMPACTED.to_string();
                if let Some(request) = request {
                    text.push_str(REQUEST);
                    text.push_str(&request);
                }
                let mut note = Message::new(Role::User, vec![Block::Text { text }]);
                note.content.extend(images);
                if let Some(session) = &self.session {
                    session.append_message(&note).map_err(storage_error)?;
                }
                self.messages.push(note);
                compacted = true;
            }
            let e = match self.stream_request(req, on) {
                Ok(message) => return Ok(message),
                Err(e) => e,
            };
            let reason = format!("{e} {}", e.body.as_deref().unwrap_or("")).to_ascii_lowercase();
            overflow = e.is_context_overflow();
            if overflow && !compacted {
                continue;
            }
            let history = regex_lite::Regex::new(
                r#"\b(?:messages\b|history\b|function.call|tool[ _](?:calls?|use|results?)|input[.\[]|invalid (?:input|message)|thinking block|content block)"#,
            )
            .unwrap();
            if overflow
                || !matches!(e.status, Some(400 | 409 | 413 | 422))
                || !history.is_match(&reason)
                || self.context_history.backup.is_none()
            {
                return Err(e);
            }
            let session = self.session.as_ref();
            self.context_history
                .record(session, &mut self.messages, ContextEdit::Restore)
                .map_err(storage_error)?;
            self.append_user("[harn] Edit rejected. Harn restored the previous history.")?;
            self.freehand.as_mut().unwrap().estimate = None;
            self.sync_context().map_err(storage_error)?;
        }
    }
}
/// The note after an automatic compaction, and what introduces the request in it.
const COMPACTED: &str = "[harn] compacted context at the model window limit";
const REQUEST: &str = ". The user's current request, word for word:\n";

impl Agent {
    /// The last prompt of the user with the lines typed since, for a compaction in the
    /// middle of the work: a summary could change the request or lose it.
    pub(super) fn current_request(&self) -> Option<String> {
        let mut lines = Vec::new();
        for message in self.messages.iter().rev().filter(|m| m.role == Role::User) {
            let mut found = Vec::new();
            for block in &message.content {
                let Block::Text { text } = block else {
                    continue;
                };
                if text.starts_with(STEERED) {
                    lines.push(text.clone());
                } else if let Some((_, request)) = text
                    .split_once(REQUEST)
                    .filter(|(note, _)| *note == COMPACTED)
                {
                    found.push(request);
                } else if block.note().is_none() {
                    found.push(text);
                }
            }
            if !found.is_empty() {
                lines.push(found.join("\n"));
                break;
            }
        }
        lines.reverse();
        let mut request = lines.join("\n");
        // A request that fills the window would only overflow it again.
        let window = self.meter.prices.window(&self.model).unwrap_or(u64::MAX);
        compaction::keep_ends(&mut request, (window / 8).min(8_000) as usize);
        (!request.is_empty()).then_some(request)
    }
}

/// The images attached since the last answer, which a summary cannot replace.
/// Those already carried over once are left out: they may be what does not fit.
fn unseen_images(messages: &[Message]) -> Vec<Block> {
    let start = messages
        .iter()
        .rposition(|m| m.role == Role::Assistant)
        .map_or(0, |i| i + 1);
    messages[start..]
        .iter()
        .filter(|m| m.content.first().is_none_or(|b| b.note().is_none()))
        .flat_map(|m| &m.content)
        .filter(|b| matches!(b, Block::Image { .. }))
        .cloned()
        .collect()
}

/// The original spelling of the arguments is sent when there is one. Forget it
/// where the arguments were edited, or the edit would never reach the server.
fn drop_stale_arguments(messages: &mut [Message]) {
    for message in messages {
        let Some(replay) = &mut message.replay else {
            continue;
        };
        for block in &message.content {
            if let Block::ToolCall { id, arguments, .. } = block
                && let Some(raw) = replay.raw_arguments.get(id)
                && serde_json::from_str::<serde_json::Value>(raw).ok().as_ref() != Some(arguments)
            {
                replay.raw_arguments.remove(id);
            }
        }
    }
}

pub(super) fn tokens(value: &(impl Serialize + ?Sized)) -> u64 {
    serde_json::to_vec(value).unwrap().len().div_ceil(4) as u64
}

/// Size of what `model` receives of the history: not harn's own records, nor the
/// thinking of another model. Each image has a fixed token cost.
pub(super) fn history_tokens(messages: &[Message], model: &ModelRef) -> u64 {
    let mut images = 0;
    let mut bytes = 0;
    for message in messages {
        let foreign = message.model.as_ref().is_some_and(|m| m != model);
        // The role and the punctuation around it.
        bytes += 16;
        for block in &message.content {
            match block {
                Block::Thinking { .. } if foreign => {}
                Block::Image { .. } => images += 1,
                block => bytes += serde_json::to_vec(block).unwrap().len() as u64,
            }
        }
    }
    bytes.div_ceil(4) + images * crate::message::IMAGE_TOKENS
}
