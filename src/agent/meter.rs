use super::*;
use crate::{
    pricing::{Prices, TurnUsage},
    session::{TurnMeta, timestamp},
};
use std::time::SystemTime;

/// What a helper reports instead of a number when it cannot price its work.
pub const UNKNOWN_COST: &str = "unknown";

#[derive(Default)]
pub struct Meter {
    pub prices: Prices,
    pub max_cost_usd: Option<f64>,
    pub budget_stopped: bool,
    /// File helper runs append their session cost to, one number (or `unknown`) per line.
    pub helpers_file: Option<std::path::PathBuf>,
    /// Cost reported by helper runs so far, part of the session cost.
    pub helpers_usd: f64,
    /// A helper could not price its own work, so the session cost is unknown.
    pub(super) helpers_unknown: bool,
    /// Same, for a helper that reported during the current prompt.
    prompt_unknown: bool,
    /// The last total each helper reported.
    pub(super) helpers: std::collections::BTreeMap<String, f64>,
    /// Helpers and costs the session file does not have yet.
    unsaved_helpers: Vec<(String, Option<f64>)>,
    /// Where this run reports its own cost, when another run started it.
    pub report_file: Option<std::path::PathBuf>,
    report_name: String,
    pub(super) turns: Vec<TurnUsage>,
    pub(super) claude_total: f64,
    pub(super) prompt_start: usize,
    /// `helpers_usd` before the current prompt.
    helpers_start: f64,
}

impl Meter {
    fn total(&self, turns: &[TurnUsage]) -> (Option<f64>, Option<&str>) {
        let mut total = 0.0;
        let mut source = None;
        for turn in turns {
            let Some((usd, src)) = self.prices.estimate(turn) else {
                return (None, None);
            };
            total += usd;
            source = match source {
                Some(prev) if prev != src => Some("mixed"),
                _ => Some(src),
            };
        }
        (Some(total), source)
    }

    pub fn prompt_cost(&self) -> (Option<f64>, Option<&str>) {
        if self.turns.len() == self.prompt_start {
            return (None, None);
        }
        let (usd, source) = self.total(&self.turns[self.prompt_start..]);
        let helpers = self.helpers_usd - self.helpers_start;
        let usd = usd.filter(|_| !self.prompt_unknown);
        (usd.map(|n| n + helpers), source.filter(|_| usd.is_some()))
    }

    /// Tokens of the current prompt, those of refused answers and compactions included.
    pub fn prompt_usage(&self) -> Usage {
        let mut total = Usage::default();
        for turn in &self.turns[self.prompt_start..] {
            total += turn.usage.unwrap_or_default();
        }
        total
    }

    pub fn session_cost(&self) -> Option<f64> {
        self.total(&self.turns)
            .0
            .filter(|_| !self.helpers_unknown)
            .map(|n| n + self.helpers_usd)
    }

    /// Add the costs helper runs reported since the last call: a plain cost, or
    /// the name of a helper and its total so far, repeated while it works.
    pub fn collect_helpers(&mut self) {
        let Some(path) = &self.helpers_file else {
            return;
        };
        let Ok(mut file) = std::fs::File::open(path) else {
            return;
        };
        // A helper writes under this lock too, and to a new file once this one is gone.
        if file.lock().is_err() {
            return;
        }
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut file, &mut text);
        let _ = std::fs::remove_file(path);
        let _ = file.unlock();
        for line in text.lines() {
            let (name, cost) = line.trim().rsplit_once(' ').unwrap_or(("", line.trim()));
            if cost == UNKNOWN_COST {
                self.helpers_unknown = true;
                self.prompt_unknown = true;
                self.unsaved_helpers.push((name.into(), None));
            } else if let Some(n) = cost
                .parse()
                .ok()
                .filter(|n: &f64| n.is_finite() && *n >= 0.0)
            {
                let before = match name {
                    "" => 0.0,
                    name => self.helpers.insert(name.into(), n).unwrap_or(0.0),
                };
                let added = (n - before).max(0.0);
                self.helpers_usd += added;
                // One record for the last words of a helper, however many it had.
                match self.unsaved_helpers.last_mut() {
                    Some((last, Some(usd))) if !name.is_empty() && last == name => *usd += added,
                    _ if added > 0.0 => self.unsaved_helpers.push((name.into(), Some(added))),
                    _ => {}
                }
            }
        }
    }

    /// Tell the run that started this one what it cost so far, so that nothing is
    /// lost if it is killed. Only the last word may be that the cost is unknown.
    pub fn report(&mut self, finished: bool) {
        let cost = self.session_cost();
        let Some(path) = &self.report_file else {
            return;
        };
        if cost == Some(0.0) || (cost.is_none() && !finished) {
            return;
        }
        if self.report_name.is_empty() {
            self.report_name = crate::session::run_id();
        }
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        if let Some(dir) = path.parent() {
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir);
        }
        let cost = cost.map_or(UNKNOWN_COST.into(), |n| n.to_string());
        let line = format!("{} {cost}\n", self.report_name);
        loop {
            let file = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(path);
            let Ok(mut file) = file else {
                return;
            };
            let _ = file.lock();
            // The run that reads the costs may have taken this file in the meantime.
            if file.metadata().is_ok_and(|m| m.nlink() == 0) {
                continue;
            }
            let _ = std::io::Write::write_all(&mut file, line.as_bytes());
            let _ = file.unlock();
            return;
        }
    }

    /// What the session may still cost, when it has a limit.
    pub(super) fn budget_left(&self) -> Option<f64> {
        let spent = self.session_cost()?;
        self.max_cost_usd.map(|limit| (limit - spent).max(0.0))
    }

    /// Session usage so far, the last request's prompt tokens and the model's
    /// context window when known.
    pub fn context(&self, model: &ModelRef) -> (Usage, u64, Option<u64>) {
        let mut total = Usage::default();
        for turn in &self.turns {
            total += turn.usage.unwrap_or_default();
        }
        let last = self.turns.last().and_then(|t| t.usage);
        (
            total,
            last.map_or(0, Usage::total_input),
            self.prices.window(model),
        )
    }

    pub(super) fn check(&mut self) -> Result<(), ProviderError> {
        self.collect_helpers();
        if let Some(limit) = self.max_cost_usd {
            let error = match self.session_cost() {
                Some(n) if n >= limit => Some(format!(
                    "session cost ${n:.4} reached --max-cost ${limit:.4}"
                )),
                None => Some("cannot enforce --max-cost: session cost is unknown".into()),
                _ => None,
            };
            if let Some(message) = error {
                self.budget_stopped = true;
                return Err(ProviderError::new(message));
            }
        }
        Ok(())
    }
}

/// Records what refused attempts cost while a request holds the provider. It fails when
/// the budget is used up.
pub(super) fn charge<'a>(
    meter: &'a mut Meter,
    session: &'a Option<Session>,
    model: &'a ModelRef,
    provider: &'a dyn Provider,
) -> impl FnMut(Usage) -> Result<(), ProviderError> + 'a {
    move |usage| {
        let turn = TurnUsage {
            usage: Some(usage),
            model: model.clone(),
            timestamp: timestamp(SystemTime::now()),
            long_write: provider.long_cache_write(),
            reported_usd: None,
        };
        if let Some(s) = session {
            s.append_usage(turn.clone()).map_err(storage_error)?;
        }
        meter.turns.push(turn);
        meter.check()
    }
}

impl Agent {
    pub(super) fn begin_meter(&mut self) -> Result<(), ProviderError> {
        // What helpers of earlier prompts still had to report is not part of this one.
        self.collect_helpers()?;
        self.meter.prompt_start = self.meter.turns.len();
        self.meter.helpers_start = self.meter.helpers_usd;
        self.meter.prompt_unknown = false;
        self.meter.budget_stopped = false;
        self.flush_pending_results()?;
        self.meter.prices.prepare(&self.model);
        for t in &self.meter.turns {
            self.meter.prices.prepare(&t.model);
        }
        self.meter.prices.poll(false);
        self.check_budget()
    }

    pub(super) fn check_budget(&mut self) -> Result<(), ProviderError> {
        let checked = self.meter.check();
        self.save_helpers()?;
        checked
    }

    /// A helper started now may use what is left, not the whole budget again. Nothing
    /// may start when the last one used it up.
    pub(super) fn share_budget(&mut self) -> Result<(), ProviderError> {
        self.check_budget()?;
        if let Some(left) = self.meter.budget_left() {
            let env = self.tool_ctx.extra_env.iter_mut();
            for (_, value) in env.filter(|(name, _)| name == "HARN_MAX_COST") {
                *value = left.to_string();
            }
        }
        Ok(())
    }

    /// Add what helpers cost since the last call to the session.
    pub fn collect_helpers(&mut self) -> Result<(), ProviderError> {
        self.meter.collect_helpers();
        self.save_helpers()
    }

    fn save_helpers(&mut self) -> Result<(), ProviderError> {
        for (name, usd) in std::mem::take(&mut self.meter.unsaved_helpers) {
            if let Some(s) = &self.session {
                s.append_helper(&name, usd).map_err(storage_error)?;
            }
        }
        Ok(())
    }

    /// The server only reports the whole usage at the end of an answer. Estimate that of
    /// a cancelled one, or the session cost would be unknown or too low from then on.
    pub(super) fn complete_usage(&self, req: &Request, answer: &mut Message) {
        if answer.stop_reason != Some(StopReason::Aborted) {
            return;
        }
        let mut usage = self.interrupted_usage(req, answer);
        if let Some(known) = answer.usage {
            usage = Usage {
                output: known.output.max(usage.output),
                ..known
            };
        }
        answer.usage = Some(usage);
    }

    fn interrupted_usage(&self, req: &Request, answer: &Message) -> Usage {
        let prefix = req.system.len().div_ceil(4) as u64 + freehand::tokens(&req.tools);
        let input = prefix + freehand::history_tokens(&self.messages, &self.model);
        let last = self.meter.turns.last();
        let cached = last
            .filter(|t| t.model == self.model)
            .and_then(|t| t.usage)
            .map_or(0, Usage::total_input)
            .min(input);
        Usage {
            input: input - cached,
            cache_read: cached,
            output: freehand::history_tokens(std::slice::from_ref(answer), &self.model),
            ..Default::default()
        }
    }

    fn usage_record(&self, usage: Option<Usage>, reported_usd: Option<f64>) -> TurnUsage {
        TurnUsage {
            usage,
            model: self.model.clone(),
            timestamp: timestamp(SystemTime::now()),
            long_write: matches!(&self.backend, Backend::Native(p) if p.long_cache_write()),
            reported_usd,
        }
    }

    pub(super) fn save_assistant(
        &mut self,
        mut message: Message,
        total_cost_usd: Option<f64>,
    ) -> Result<(), ProviderError> {
        message.model = Some(self.model.clone());
        let delta =
            total_cost_usd.map(|n| crate::session::reported_delta(self.meter.claude_total, n));
        let turn = self.usage_record(message.usage, delta);
        if let Some(s) = &self.session {
            s.append_turn(
                &message,
                TurnMeta {
                    timestamp: Some(turn.timestamp.clone()),
                    long_write: turn.long_write,
                    total_cost_usd,
                },
            )
            .map_err(storage_error)?;
        }
        if let Some(n) = total_cost_usd {
            self.meter.claude_total = n;
        }
        self.context_history.backup = None;
        self.messages.push(message);
        self.meter.turns.push(turn);
        Ok(())
    }

    pub(super) fn record_summary_usage(
        &mut self,
        message: &Message,
        reported: Option<f64>,
    ) -> Result<(), ProviderError> {
        let turn = self.usage_record(message.usage, reported);
        if let Some(s) = &self.session {
            s.append_usage(turn.clone()).map_err(storage_error)?;
        }
        self.meter.turns.push(turn);
        Ok(())
    }

    pub(super) fn end_turn(
        &mut self,
        turn: usize,
        cumulative: Usage,
        context_tokens: Option<u64>,
        mut status: String,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.meter.prices.poll(false);
        let last = self.meter.turns.last().expect("completed turn");
        let cost = self.meter.prices.estimate(last);
        let session_cost_usd = self.meter.session_cost();
        status.push_str(&format!(" · cache {:.1}%", cumulative.cache_percent()));
        if let Some((usd, source)) = cost {
            let label = if self.model.provider == "chatgpt" {
                " api-equiv"
            } else if source == "reported" {
                " reported"
            } else {
                ""
            };
            status.push_str(&format!(" · ≈${usd:.4}{label}"));
            if let Some(n) = session_cost_usd {
                if source == "reported" {
                    status.push_str(&format!(" · session ≈${n:.2} api-equiv"));
                } else {
                    status.push_str(&format!(" · session ≈${n:.4}{label}"));
                }
            } else {
                status.push_str(" · session cost unknown");
            }
        }
        on(AgentEvent::TurnEnd {
            turn,
            usage: last.usage.unwrap_or_default(),
            cumulative,
            context_tokens,
            status,
            cost_usd: cost.map(|(n, _)| n),
            cost_source: cost.map(|(_, s)| s.to_owned()),
            session_cost_usd,
        });
        let checked = self.check_budget();
        self.meter.report(false);
        if let Err(error) = checked {
            self.flush_pending_results()?;
            return Err(error);
        }
        Ok(())
    }
}
