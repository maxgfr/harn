//! USD estimates use disjoint token counts and the input context of each request.
mod catalog;

use crate::{config::Config, message::Usage, provider::ModelRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    thread::JoinHandle,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    #[default]
    Catalogs,
    LlmModels,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PricingConfig {
    pub source: Source,
    pub fetch: Option<bool>,
    pub models: BTreeMap<String, Rates>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

impl Rates {
    pub(crate) fn valid(&self) -> bool {
        [
            Some(self.input),
            Some(self.output),
            self.cache_read,
            self.cache_write,
        ]
        .into_iter()
        .flatten()
        .all(|n| n.is_finite() && n >= 0.0)
    }

    fn cost(&self, u: Usage, long_write: bool) -> f64 {
        let write = if long_write {
            self.input * 2.0
        } else {
            self.cache_write.unwrap_or(self.input)
        };
        (self.input * u.input as f64
            + self.output * u.output as f64
            + self.cache_read.unwrap_or(self.input) * u.cache_read as f64
            + write * u.cache_write as f64)
            / 1_000_000.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Price {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<u64>,
    rates: Rates,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tiers: BTreeMap<u64, Rates>,
    source: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Catalog {
    source: Source,
    fetched_at: u64,
    #[serde(default)]
    attempted_at: u64,
    models: BTreeMap<String, Price>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnUsage {
    pub model: ModelRef,
    pub usage: Option<Usage>,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub long_write: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_usd: Option<f64>,
}

#[derive(Default)]
pub struct Prices {
    config: PricingConfig,
    local: BTreeSet<String>,
    home: Option<PathBuf>,
    catalog: Catalog,
    worker: Option<JoinHandle<std::io::Result<(Catalog, bool)>>>,
    failed: bool,
    next_check: u64,
}

impl Prices {
    pub fn configured(&self) -> bool {
        self.home.is_some()
    }

    pub fn new(config: &Config, home: PathBuf) -> Self {
        let local = config
            .providers
            .iter()
            .filter(|(_, p)| {
                p.base_url
                    .parse::<ureq::http::Uri>()
                    .ok()
                    .and_then(|u| u.host().map(str::to_owned))
                    .is_some_and(|host| {
                        host.eq_ignore_ascii_case("localhost")
                            || host
                                .trim_matches(['[', ']'])
                                .parse::<std::net::IpAddr>()
                                .is_ok_and(|ip| ip.is_loopback())
                    })
            })
            .map(|(name, _)| name.clone())
            .collect();
        Self {
            catalog: catalog::load(&home),
            config: config.pricing.clone(),
            local,
            home: Some(home),
            ..Self::default()
        }
    }

    fn local(&self, model: &ModelRef) -> bool {
        matches!(model.provider.as_str(), "ollama" | "lmstudio")
            || self.local.contains(&model.provider)
    }

    fn override_rates(&self, model: &ModelRef) -> Option<&Rates> {
        self.config.models.get(&model.to_string()).or_else(|| {
            (model.provider == "chatgpt")
                .then(|| self.config.models.get(&format!("openai/{}", model.model)))
                .flatten()
        })
    }

    /// Start at most one background refresh. The hot path only polls for completion.
    pub fn prepare(&mut self, model: &ModelRef) {
        let Some(home) = self.home.as_ref() else {
            return;
        };
        let now = catalog::now();
        if self.worker.is_some()
            || now < self.next_check
            || self.local(model)
            || model.provider == "claude-code"
            || self.override_rates(model).is_some()
        {
            return;
        }
        let home = home.clone();
        let source = self.config.source;
        if self.config.fetch == Some(false) || std::env::var("HARN_OFFLINE").as_deref() == Ok("1") {
            self.next_check = u64::MAX;
            return;
        }
        if self.catalog.source == source && catalog::fresh(&self.catalog) {
            self.next_check = self
                .catalog
                .attempted_at
                .max(self.catalog.fetched_at)
                .saturating_add(86400);
            return;
        }
        self.next_check = now + 86400;
        self.worker = std::thread::Builder::new()
            .name("harn-prices".into())
            .spawn(move || catalog::refresh(&home, source))
            .ok();
        self.failed = self.worker.is_none();
    }

    pub fn poll(&mut self, wait: bool) {
        if self
            .worker
            .as_ref()
            .is_some_and(|w| wait || w.is_finished())
            && let Some(worker) = self.worker.take()
        {
            match worker.join() {
                Ok(Ok((catalog, failed))) => {
                    self.catalog = catalog;
                    self.failed = failed;
                }
                _ => self.failed = true,
            }
        }
    }

    pub fn take_failure(&mut self) -> bool {
        std::mem::take(&mut self.failed)
    }

    pub(crate) fn window(&self, model: &ModelRef) -> Option<u64> {
        self.price(model)?.window.filter(|n| *n > 0)
    }

    fn price(&self, model: &ModelRef) -> Option<&Price> {
        // The catalogs know these providers under another name.
        let provider = match model.provider.as_str() {
            "chatgpt" => "openai",
            "kimi" => "moonshotai",
            "qwen" => "alibaba",
            name => name,
        };
        let id = format!("{provider}/{}", model.model);
        self.catalog
            .models
            .get(&id)
            .or_else(|| {
                id.strip_prefix("openrouter/")
                    .and_then(|k| self.catalog.models.get(k))
            })
            .or_else(|| self.catalog.models.get(&format!("openrouter/{id}")))
    }

    pub fn estimate(&self, turn: &TurnUsage) -> Option<(f64, &str)> {
        let model = &turn.model;
        if turn.reported_usd.is_some() || model.provider == "claude-code" {
            return turn.reported_usd.map(|n| (n, "reported"));
        }
        if let Some(rate) = self.override_rates(model) {
            return Some((rate.cost(turn.usage?, false), "override"));
        }
        if self.local(model) {
            return Some((0.0, "local"));
        }
        let price = self.price(model)?;
        let u = turn.usage?;
        let rate = price
            .tiers
            .range(..u.total_input())
            .next_back()
            .map_or(&price.rates, |(_, r)| r);
        Some((rate.cost(u, turn.long_write), &price.source))
    }
}

#[cfg(test)]
mod tests;
