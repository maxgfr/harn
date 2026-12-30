//! Read the append-only ledger, including history removed from active context.
use super::*;
use crate::pricing::TurnUsage;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub(crate) struct TurnMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub long_write: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Accounting {
    pub turns: Vec<TurnUsage>,
    pub context: ContextHistory,
    pub system: Option<String>,
    pub freehand_prompt: Option<(String, PathBuf)>,
    pub claude_total: f64,
    pub freehand: Option<bool>,
    /// What helper runs cost, and whether one could not tell.
    pub helpers: (f64, bool),
    /// The last total of each helper, which goes on reporting while it works.
    pub helper_totals: std::collections::BTreeMap<String, f64>,
    helper_turns: Vec<TurnUsage>,
}

/// Stands for helper runs in usage records: `harn usage` lists them by it.
const HELPER: (&str, &str) = ("harn", "helper");

impl TurnUsage {
    /// Whether this is a cost helper runs reported, not a response of the model.
    pub fn is_helper(&self) -> bool {
        (self.model.provider.as_str(), self.model.model.as_str()) == HELPER
    }
}

impl Accounting {
    pub(super) fn observe(&mut self, entry: &Entry, model: &ModelRef, created: &str) {
        match entry {
            Entry::Message { message, meta, .. } if message.role == Role::Assistant => {
                let reported_usd = meta.total_cost_usd.map(|total| {
                    let delta = reported_delta(self.claude_total, total);
                    self.claude_total = total;
                    delta
                });
                self.turns.push(TurnUsage {
                    model: message.model.as_ref().unwrap_or(model).clone(),
                    usage: message.usage,
                    timestamp: meta.timestamp.as_deref().unwrap_or(created).into(),
                    long_write: meta.long_write,
                    reported_usd,
                });
            }
            Entry::SystemPrompt { text } => self.system = Some(text.clone()),
            Entry::FreehandPrompt { text, context } => {
                self.freehand_prompt = Some((text.clone(), context.clone()));
            }
            Entry::Mode { mode } => self.freehand = Some(mode == "freehand"),
            Entry::ContextEdit(_) if self.freehand.is_none() => self.freehand = Some(true),
            Entry::Usage { turn, helper } if turn.is_helper() => {
                match turn.reported_usd {
                    Some(usd) => {
                        self.helpers.0 += usd;
                        if let Some(name) = helper {
                            *self.helper_totals.entry(name.clone()).or_default() += usd;
                        }
                    }
                    None => self.helpers.1 = true,
                }
                self.helper_turns.push(turn.clone());
            }
            Entry::Usage { turn, .. } => self.turns.push(turn.clone()),
            Entry::Compaction { .. } | Entry::ClaudeSession { .. } | Entry::ModelChange { .. } => {
                self.claude_total = 0.0
            }
            _ => {}
        }
    }
}

impl Session {
    pub fn usage(&self) -> io::Result<Vec<TurnUsage>> {
        let mut reader = BufReader::new(open_regular(&self.path, false)?);
        let header = read_header(&mut reader)?;
        let mut model: ModelRef = header.model.parse().map_err(io::Error::other)?;
        let mut state = Accounting::default();
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
                break;
            }
            let entry =
                serde_json::from_slice(&line).map_err(|_| invalid("invalid session record"))?;
            state.observe(&entry, &model, &header.created);
            if let Entry::ModelChange { model: next } = entry {
                model = next.parse().map_err(io::Error::other)?;
            }
        }
        state.turns.append(&mut state.helper_turns);
        Ok(state.turns)
    }

    pub(crate) fn append_system(&self, text: &str) -> io::Result<()> {
        self.append(Entry::SystemPrompt { text: text.into() })
    }

    pub(crate) fn append_freehand_prompt(&self, text: &str, context: &Path) -> io::Result<()> {
        self.append(Entry::FreehandPrompt {
            text: text.into(),
            context: context.into(),
        })
    }

    pub(crate) fn append_helper(&self, name: &str, reported_usd: Option<f64>) -> io::Result<()> {
        self.append(Entry::Usage {
            turn: TurnUsage {
                model: ModelRef {
                    provider: HELPER.0.into(),
                    model: HELPER.1.into(),
                },
                usage: None,
                timestamp: timestamp(SystemTime::now()),
                long_write: false,
                reported_usd,
            },
            helper: (!name.is_empty()).then(|| name.into()),
        })
    }

    /// Where helpers of this conversation report their cost, also those that outlive
    /// the run that started them.
    pub fn helpers_file(&self) -> PathBuf {
        // The helpers run in the directory of the conversation, not in that of this run.
        std::path::absolute(&self.path)
            .unwrap_or_else(|_| self.path.clone())
            .with_file_name(format!("{}.helpers", self.header.id))
    }

    pub(crate) fn append_usage(&self, turn: TurnUsage) -> io::Result<()> {
        self.append(Entry::Usage { turn, helper: None })
    }

    pub(crate) fn append_turn(&self, message: &Message, meta: TurnMeta) -> io::Result<()> {
        self.append(Entry::Message {
            message: message.clone(),
            journaled: message.role == Role::Assistant,
            meta,
        })
    }
}

/// A new Claude conversation (or a reset reported counter) starts from zero.
pub(crate) fn reported_delta(previous: f64, total: f64) -> f64 {
    if total < previous {
        total
    } else {
        total - previous
    }
}
