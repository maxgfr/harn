//! Ollama's OpenAI adapter does not forward num_ctx. Inspect the running model
//! after the first request opens, including when that request cold-started it.
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Monitor {
    session: Option<String>,
    context: Option<Context>,
    warned: bool,
}

#[derive(Clone, Copy)]
pub struct Context {
    pub loaded: u64,
    pub maximum: Option<u64>,
}

impl Context {
    pub fn advice(&self, estimate: u64) -> String {
        let target = estimate.max(32768).min(self.maximum.unwrap_or(u64::MAX));
        let mut advice = format!("Set OLLAMA_CONTEXT_LENGTH={target} and restart Ollama.");
        if estimate > target {
            advice
                .push_str(" Use /compact or shorten the prompt to fit the model's context window.");
        }
        advice
    }
}

pub const DEFAULT_BASE: &str = "http://localhost:11434/v1";

pub struct Inspector {
    base: String,
    agent: ureq::Agent,
    auth: Option<String>,
}

impl Inspector {
    pub fn new(base: &str, key: Option<&str>) -> Self {
        let base = base.trim_end_matches('/').trim_end_matches("/v1");
        Self {
            base: base.into(),
            agent: ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(2)))
                .max_redirects(0)
                .build()
                .into(),
            auth: key.map(|k| format!("Bearer {k}")),
        }
    }

    pub fn loaded_models(&self) -> Option<Vec<(String, u64)>> {
        let mut req = self.agent.get(format!("{}/api/ps", self.base));
        if let Some(auth) = &self.auth {
            req = req.header("authorization", auth);
        }
        let v = body(req.call().ok()?.into_body())?;
        Some(
            v["models"]
                .as_array()?
                .iter()
                .filter_map(|m| {
                    let model = m["name"].as_str().or(m["model"].as_str())?;
                    Some((
                        model.to_owned(),
                        m["context_length"].as_u64().filter(|n| *n > 0)?,
                    ))
                })
                .collect(),
        )
    }

    /// Names of the models pulled on this server.
    pub fn installed_models(&self) -> Option<Vec<String>> {
        let mut req = self.agent.get(format!("{}/api/tags", self.base));
        if let Some(auth) = &self.auth {
            req = req.header("authorization", auth);
        }
        let v = body(req.call().ok()?.into_body())?;
        Some(
            v["models"]
                .as_array()?
                .iter()
                .filter_map(|m| m["name"].as_str().or(m["model"].as_str()))
                .map(String::from)
                .collect(),
        )
    }

    pub fn maximum(&self, model: &str) -> Option<u64> {
        let mut req = self
            .agent
            .post(format!("{}/api/show", self.base))
            .header("content-type", "application/json");
        if let Some(auth) = &self.auth {
            req = req.header("authorization", auth);
        }
        let v = body(
            req.send(json!({"model":model}).to_string())
                .ok()?
                .into_body(),
        )?;
        let info = &v["model_info"];
        let arch = info["general.architecture"].as_str()?;
        info[format!("{arch}.context_length")]
            .as_u64()
            .filter(|n| *n > 0)
    }
}

fn body(mut body: ureq::Body) -> Option<Value> {
    serde_json::from_slice(
        &body
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .ok()?,
    )
    .ok()
}

impl Monitor {
    pub(crate) fn check(
        &mut self,
        session: &str,
        base: &str,
        model: &str,
        key: Option<&str>,
        request_bytes: usize,
    ) -> Option<String> {
        if self.session.as_deref() != Some(session) {
            let inspector = Inspector::new(base, key);
            let maximum = inspector.maximum(model);
            self.context = inspector
                .loaded_models()
                .unwrap_or_default()
                .into_iter()
                .find(|(name, _)| {
                    name.trim_end_matches(":latest") == model.trim_end_matches(":latest")
                })
                .map(|(_, loaded)| Context { loaded, maximum });
            self.session = Some(session.into());
            self.warned = false;
        }
        let ctx = self.context?;
        if self.warned {
            return None;
        }
        // Estimate on the wire representation so tool schemas and history count.
        let estimated = request_bytes.div_ceil(4) as u64;
        if estimated <= ctx.loaded {
            return None;
        }
        self.warned = true;
        Some(format!(
            "[harn] Ollama loaded {} tokens for {model}; the estimated prompt is {estimated} tokens and may be truncated. {}",
            ctx.loaded,
            ctx.advice(estimated)
        ))
    }
}
