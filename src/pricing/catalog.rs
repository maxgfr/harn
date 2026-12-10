use super::{Catalog, Price, Rates, Source};
use crate::config::{locked, private_dir};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Read, Seek},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 32 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(4);

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn fresh(c: &Catalog) -> bool {
    now().saturating_sub(c.attempted_at.max(c.fetched_at)) < 86400
}

pub(super) fn load(home: &Path) -> Catalog {
    OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(home.join("prices.json"))
        .ok()
        .filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() <= LIMIT))
        .and_then(|f| serde_json::from_reader(io::BufReader::new(f.take(LIMIT))).ok())
        .unwrap_or_default()
}

fn rates(value: &Value) -> Option<Rates> {
    let r: Rates = serde_json::from_value(value.clone()).ok()?;
    r.valid().then_some(r)
}

pub(super) fn models_dev(data: &Value, models: &mut BTreeMap<String, Price>, source: &str) {
    for (provider, catalog) in data.as_object().into_iter().flatten() {
        for (id, model) in catalog["models"].as_object().into_iter().flatten() {
            let cost = &model["cost"];
            let Some(base) = rates(cost) else { continue };
            let mut tiers = BTreeMap::new();
            for tier in cost["tiers"].as_array().into_iter().flatten() {
                if tier["tier"]["type"] == "context"
                    && let Some(size) = tier["tier"]["size"].as_u64()
                    && let Some(rate) = rates(tier)
                {
                    tiers.insert(size, rate);
                }
            }
            if tiers.is_empty()
                && let Some(rate) = rates(&cost["context_over_200k"])
            {
                tiers.insert(200_000, rate);
            }
            models.insert(
                format!("{provider}/{id}"),
                Price {
                    rates: base,
                    tiers,
                    source: source.into(),
                },
            );
        }
    }
}

pub(super) fn merge_router(data: &[Value], models: &mut BTreeMap<String, Price>, source: &str) {
    for model in data {
        let Some(id) = model["id"].as_str() else {
            continue;
        };
        let pricing = &model["pricing"];
        let million = |name: &str| {
            pricing[name]
                .as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| pricing[name].as_f64())
                .map(|r| r * 1_000_000.0)
        };
        let (Some(input), Some(output)) = (million("prompt"), million("completion")) else {
            continue;
        };
        let rates = Rates {
            input,
            output,
            cache_read: million("input_cache_read"),
            cache_write: million("input_cache_write"),
        };
        if rates.valid() {
            let key = format!("openrouter/{id}");
            if !models.contains_key(&key) && !models.contains_key(id) {
                models.insert(
                    key,
                    Price {
                        rates,
                        tiers: BTreeMap::new(),
                        source: source.into(),
                    },
                );
            }
        }
    }
}

fn cli(command: &str, home: &Path) -> Option<Value> {
    let mut output = tempfile::tempfile().ok()?;
    let mut child = Command::new("llm-models")
        .args(["--quiet", command])
        .current_dir(home)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().ok()?)
        .process_group(0)
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None)
                if start.elapsed() < TIMEOUT
                    && output.metadata().is_ok_and(|m| m.len() <= LIMIT) =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                crate::tools::kill_group(child.id());
                let _ = child.wait();
                return None;
            }
        }
    }
    output.rewind().ok()?;
    serde_json::from_reader(io::BufReader::new(output.take(LIMIT))).ok()
}

pub(super) fn refresh(home: &Path, source: Source) -> io::Result<(Catalog, bool)> {
    private_dir(home)?;
    let _lock = locked(&home.join("prices.lock"), true)?;
    let mut catalog = load(home);
    if source == catalog.source && fresh(&catalog) {
        return Ok((catalog, false));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let get = |command, url: &str| match source {
        Source::LlmModels => cli(command, home),
        Source::Catalogs => {
            let bytes = agent
                .get(url)
                .call()
                .ok()?
                .into_body()
                .with_config()
                .limit(LIMIT)
                .read_to_vec()
                .ok()?;
            serde_json::from_slice(&bytes).ok()
        }
    };
    let mut models = BTreeMap::new();
    let label = |direct| {
        if source == Source::Catalogs {
            direct
        } else {
            "llm-models"
        }
    };
    let dev = get("models-dev", "https://models.dev/api.json");
    if let Some(data) = dev {
        models_dev(&data, &mut models, label("models.dev"));
    }
    let missing_dev = models.is_empty();
    if missing_dev {
        models = std::mem::take(&mut catalog.models);
    }
    let router = get("openrouter", "https://openrouter.ai/api/v1/models");
    let router = router
        .as_ref()
        .and_then(|v| v.as_array().or_else(|| v["data"].as_array()))
        .filter(|a| !a.is_empty());
    if let Some(data) = router {
        merge_router(data, &mut models, label("openrouter"));
    }
    let failed = missing_dev || router.is_none();
    catalog.attempted_at = now();
    catalog.source = source;
    if !missing_dev || router.is_some() {
        catalog.fetched_at = catalog.attempted_at;
    }
    if failed {
        catalog.models.extend(models);
    } else {
        catalog.models = models;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(home)?;
    {
        use io::Write;
        let mut writer = io::BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(&mut writer, &catalog)?;
        writer.flush()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(home.join("prices.json"))?;
    Ok((catalog, failed))
}
