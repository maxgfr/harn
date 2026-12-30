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
    helpers_unknown: bool,
    pub(super) turns: Vec<TurnUsage>,
    pub(super) claude_total: f64,
    pub(super) prompt_start: usize,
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
        self.total(&self.turns[self.prompt_start..])
    }

    pub fn session_cost(&self) -> Option<f64> {
        self.total(&self.turns)
            .0
            .filter(|_| !self.helpers_unknown)
            .map(|n| n + self.helpers_usd)
    }

    /// Add the costs helper runs reported since the last call.
    pub fn collect_helpers(&mut self) {
        let Some(path) = &self.helpers_file else {
            return;
        };
        // Move the file first so a helper finishing now starts a new one.
        let taken = path.with_extension(format!("taken-{}", std::process::id()));
        if std::fs::rename(path, &taken).is_err() {
            return;
        }
        let text = std::fs::read_to_string(&taken).unwrap_or_default();
        let _ = std::fs::remove_file(&taken);
        self.helpers_unknown |= text.lines().any(|line| line.trim() == UNKNOWN_COST);
        self.helpers_usd += text
            .lines()
            .filter_map(|line| line.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0)
            .sum::<f64>();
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

impl Agent {
    pub(super) fn begin_meter(&mut self) -> Result<(), ProviderError> {
        self.meter.prompt_start = self.meter.turns.len();
        self.meter.budget_stopped = false;
        self.flush_pending_results()?;
        self.meter.prices.prepare(&self.model);
        for t in &self.meter.turns {
            self.meter.prices.prepare(&t.model);
        }
        self.meter.prices.poll(false);
        self.meter.check()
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
        if let Err(error) = self.meter.check() {
            self.flush_pending_results()?;
            return Err(error);
        }
        Ok(())
    }
}
