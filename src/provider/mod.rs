mod debug_requests;
mod http;
#[cfg(test)]
use http::streaming_agent;
pub(crate) use http::with_cancel;
use http::{StreamingClient, http_post};
pub mod anthropic;
pub mod ollama;
pub mod openai_chat;
pub mod openai_responses;
pub mod sse;

use crate::{
    config::Config,
    message::{Message, StopReason, Usage},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fmt,
    str::FromStr,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub provider: String,
    pub model: String,
}

impl FromStr for ModelRef {
    type Err = ProviderError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.split_once('/') {
            Some((provider, model)) if !provider.is_empty() && !model.is_empty() => Ok(Self {
                provider: provider.into(),
                model: model.into(),
            }),
            _ => Err(ProviderError::new("model must be provider/model")),
        }
    }
}

impl fmt::Display for ModelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.provider, self.model)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub system: String,
    #[serde(default)]
    pub session_id: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    pub reasoning: Option<String>,
}

impl Request {
    // Older serialized library requests can omit session_id. Keep their key
    // stable for the lifetime of the provider, just like a CLI conversation.
    fn cache_key<'a>(&'a self, fallback: &'a std::sync::OnceLock<String>) -> &'a str {
        if self.session_id.is_empty() {
            fallback.get_or_init(crate::session::run_id)
        } else {
            &self.session_id
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Event {
    TextDelta(String),
    ThinkingDelta(String),
    ToolCallStart { id: String, name: String },
    ToolCallDelta { id: String, partial_json: String },
    Done(Message),
}

pub trait Provider {
    /// Use a request-level cache breakpoint to keep serialized message prefixes stable.
    fn automatic_cache(&mut self, _enabled: bool) {}
    fn long_cache_write(&self) -> bool {
        false
    }
    fn credential_vars(&self) -> &[String] {
        &[]
    }
    fn default_max_tokens(&self) -> u32 {
        8192
    }
    /// Built-in adapters filter provider-specific state while serializing.
    fn filters_history(&self) -> bool {
        false
    }

    fn stream(
        &self,
        req: &Request,
        on_event: &mut dyn FnMut(&Event),
        cancel: &AtomicBool,
    ) -> Result<Message, ProviderError>;
}

#[derive(Clone)]
pub struct ProviderError {
    pub status: Option<u16>,
    pub body: Option<String>,
    pub retry_after: Option<Duration>,
    pub request_id: Option<String>,
    message: String,
    detail: Option<Box<str>>,
    pub(crate) io_kind: Option<std::io::ErrorKind>,
    transient: bool,
    /// The request never reached the server, as when the network drops.
    unreachable: bool,
    no_retry: bool,
    /// What the server charged for an answer that ended in this error.
    pub(crate) usage: Option<Box<Usage>>,
}

fn context_overflow(reason: &str) -> bool {
    regex_lite::Regex::new(r"context[_ ](?:length|window)[_ ]exceeded|maximum context length|(?:context|prompt|input) (?:is )?too long|exceed(?:s|ed)? (?:the |your )?(?:model.s |available )?context (?:window|limit|size)|input token count.{0,40}exceeds the maximum|maximum prompt length").unwrap().is_match(reason)
}

impl ProviderError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            status: None,
            body: None,
            retry_after: None,
            request_id: None,
            message: message.into(),
            detail: None,
            io_kind: None,
            transient: false,
            unreachable: false,
            no_retry: false,
            usage: None,
        }
    }

    /// Whether the server refused the request because it exceeds the context window.
    pub(crate) fn is_context_overflow(&self) -> bool {
        let body = self.body.as_deref().unwrap_or("");
        context_overflow(&format!("{self} {body}").to_ascii_lowercase())
    }

    pub(crate) fn set_transient(&mut self, transient: bool) {
        self.transient = transient;
    }

    pub(crate) fn with_usage(mut self, usage: Option<Usage>) -> Self {
        self.usage = usage.map(Box::new);
        self
    }

    pub fn retryable(&self) -> bool {
        !self.no_retry
            && (self.transient || matches!(self.status, Some(429 | 500..=599)))
            // The same request would be too long again.
            && !self.is_context_overflow()
    }

    pub(crate) fn stream_error(value: &Value) -> Self {
        let mut e = Self::new("provider reported a streaming error");
        // OpenRouter reports the HTTP status it could no longer send, e.g. 429 or 502.
        e.status = value["code"]
            .as_u64()
            .and_then(|code| u16::try_from(code).ok())
            .filter(|code| (400..600).contains(code));
        let kind = value["code"]
            .as_str()
            .or(value["type"].as_str())
            .unwrap_or("");
        if kind == "context_length_exceeded"
            || value["message"]
                .as_str()
                .is_some_and(|s| context_overflow(&s.to_ascii_lowercase()))
        {
            e.body = Some("context_length_exceeded".into());
        }
        e.transient = matches!(
            kind,
            "overloaded_error"
                | "rate_limit_error"
                | "api_error"
                | "timeout_error"
                | "server_error"
                | "rate_limit_exceeded"
                | "server_is_overloaded"
                | "slow_down"
        );
        e.detail = value["message"]
            .as_str()
            .map(|s| {
                http::redact(s, &[])
                    .trim()
                    .chars()
                    .take(300)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty())
            .map(Into::into);
        e
    }

    pub(crate) fn io(error: std::io::Error) -> Self {
        let timeout = error.kind() == std::io::ErrorKind::TimedOut
            || matches!(
                error
                    .get_ref()
                    .and_then(|e| e.downcast_ref::<ureq::Error>()),
                Some(ureq::Error::Timeout(_))
            );
        let mut e = Self::new(if timeout {
            "timed out while reading provider stream"
        } else if error.kind() == std::io::ErrorKind::InvalidData {
            "invalid or oversized stream frame"
        } else {
            "connection interrupted while reading stream"
        });
        e.io_kind = Some(if timeout {
            std::io::ErrorKind::TimedOut
        } else {
            error.kind()
        });
        e.transient = timeout
            || matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::WouldBlock
            );
        e
    }
}

// Debug uses the same bounded, redacted diagnostic as Display.
impl fmt::Debug for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(status) = self.status {
            write!(f, " (HTTP {status})")?;
        }
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
        }
        if let Some(after) = self.retry_after
            && after > Duration::from_secs(60)
        {
            write!(f, " (retry after {} seconds)", after.as_secs())?;
        }
        Ok(())
    }
}
impl std::error::Error for ProviderError {}

pub fn with_retry<T>(
    cancel: &AtomicBool,
    mut attempt: impl FnMut() -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    for n in 0.. {
        let result = attempt();
        match result {
            // About 15 seconds for a server in trouble, a minute for a lost network.
            Err(e)
                if n < if e.unreachable { 6 } else { 4 }
                    && e.retryable()
                    && !cancel.load(Ordering::Relaxed) =>
            {
                let delay = e.retry_after.unwrap_or(Duration::from_secs(1 << n));
                if delay > Duration::from_secs(60) {
                    return Err(e);
                }
                let start = Instant::now();
                while start.elapsed() < delay && !cancel.load(Ordering::Relaxed) {
                    thread::sleep(
                        delay
                            .saturating_sub(start.elapsed())
                            .min(Duration::from_millis(50)),
                    );
                }
                if cancel.load(Ordering::Relaxed) {
                    return Err(e);
                }
            }
            other => return other,
        }
    }
    unreachable!()
}

pub(crate) fn finish(
    mut message: Message,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(&Event),
) -> Message {
    if cancel.load(Ordering::Relaxed) {
        message.stop_reason = Some(StopReason::Aborted);
    }
    on(&Event::Done(message.clone()));
    message
}

// Retry-After accepts either delay-seconds or an HTTP date (IMF-fixdate).
pub(crate) fn retry_delay(value: &str, now: SystemTime) -> Option<Duration> {
    if let Ok(secs) = value.trim().parse() {
        return Some(Duration::from_secs(secs));
    }
    let parts: Vec<_> = value.split_ascii_whitespace().collect();
    let [_, day, month, year, time, "GMT"] = parts.as_slice() else {
        return None;
    };
    let day: u64 = day.parse().ok()?;
    let year: u64 = year.parse().ok()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| m == month)?;
    if !(1970..=9999).contains(&year) {
        return None;
    }
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let months = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=months[month]).contains(&day) {
        return None;
    }
    let mut times = time.split(':').map(str::parse::<u64>);
    let h = times.next()?.ok()?;
    let m = times.next()?.ok()?;
    let s = times.next()?.ok()?;
    if h > 23 || m > 59 || s > 60 || times.next().is_some() {
        return None;
    }
    let days = (1970..year)
        .map(|y| if leap(y) { 366 } else { 365 })
        .sum::<u64>()
        + months[..month].iter().sum::<u64>()
        + day
        - 1;
    let date = UNIX_EPOCH + Duration::from_secs(days * 86400 + h * 3600 + m * 60 + s);
    Some(date.duration_since(now).unwrap_or_default())
}

fn openai_max_tokens(model: &str) -> u32 {
    if model.starts_with("gpt-4o-mini")
        || model.starts_with("gpt-4o-2024-08")
        || model.starts_with("gpt-4o-2024-11")
        || model == "gpt-4o"
    {
        16384
    } else if model.starts_with("gpt-4o")
        || model.starts_with("gpt-4-")
        || model == "gpt-4"
        || model.starts_with("gpt-3.5")
    {
        4096
    } else {
        32000
    }
}

const MAX_ITEMS: usize = 4096;
fn item_index(index: u64) -> Result<u64, ProviderError> {
    if index < MAX_ITEMS as u64 {
        Ok(index)
    } else {
        Err(ProviderError::new("provider response exceeds item limit"))
    }
}

pub fn from_model_ref(
    model: &ModelRef,
    config: &Config,
) -> Result<Box<dyn Provider>, ProviderError> {
    from_model_ref_with_account(model, config, None)
}

pub fn from_model_ref_with_account(
    model: &ModelRef,
    config: &Config,
    account: Option<&str>,
) -> Result<Box<dyn Provider>, ProviderError> {
    let inner = build(model, config, account)?;
    let vars: Vec<_> = config
        .providers
        .values()
        .filter_map(|p| p.api_key_env.clone())
        .collect();
    if vars.is_empty() {
        Ok(inner)
    } else {
        Ok(Box::new(Configured { inner, vars }))
    }
}

struct Configured {
    inner: Box<dyn Provider>,
    vars: Vec<String>,
}
impl Provider for Configured {
    fn automatic_cache(&mut self, enabled: bool) {
        self.inner.automatic_cache(enabled);
    }
    fn long_cache_write(&self) -> bool {
        self.inner.long_cache_write()
    }
    fn credential_vars(&self) -> &[String] {
        &self.vars
    }
    fn filters_history(&self) -> bool {
        self.inner.filters_history()
    }
    fn default_max_tokens(&self) -> u32 {
        self.inner.default_max_tokens()
    }
    fn stream(
        &self,
        req: &Request,
        on: &mut dyn FnMut(&Event),
        cancel: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        self.inner.stream(req, on, cancel)
    }
}

fn build(
    model: &ModelRef,
    config: &Config,
    account: Option<&str>,
) -> Result<Box<dyn Provider>, ProviderError> {
    use std::env;
    if model.provider == "chatgpt" {
        let session = crate::auth::Store::from_env()?.session(account)?;
        return Ok(Box::new(openai_responses::OpenAiResponses::chatgpt(
            model.clone(),
            session,
        )));
    }
    let (api, base, key_env) = if let Some(custom) = config.providers.get(&model.provider) {
        (
            custom.api.as_str(),
            custom.base_url.clone(),
            custom.api_key_env.as_deref(),
        )
    } else {
        match model.provider.as_str() {
            "anthropic" => (
                "anthropic",
                env::var("ANTHROPIC_BASE_URL")
                    .unwrap_or_else(|_| "https://api.anthropic.com".into()),
                Some("ANTHROPIC_API_KEY"),
            ),
            "openai" => (
                "openai-responses",
                crate::auth::api_base(),
                Some("OPENAI_API_KEY"),
            ),
            "openrouter" => (
                "openai-chat",
                "https://openrouter.ai/api/v1".into(),
                Some("OPENROUTER_API_KEY"),
            ),
            "ollama" => ("openai-chat", ollama::DEFAULT_BASE.into(), None),
            "lmstudio" => ("openai-chat", "http://localhost:1234/v1".into(), None),
            name => match crate::config::PRESETS.iter().find(|p| p.0 == name) {
                Some((_, base, key, _)) => ("anthropic", base.to_string(), Some(*key)),
                None => return Err(ProviderError::new("unknown model provider")),
            },
        }
    };
    // The environment wins over a key saved with `harn key set`.
    let key = key_env
        .map(|name| {
            env::var(name)
                .ok()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    crate::config::stored_keys()
                        .ok()?
                        .remove(&model.provider)
                        .filter(|s| !s.is_empty())
                })
                .ok_or_else(|| {
                    ProviderError::new(format!(
                        "missing environment variable {name} (or run harn key set {})",
                        model.provider
                    ))
                })
        })
        .transpose()?
        .or_else(|| {
            // Custom endpoints without api_key_env can still use a saved key.
            crate::config::stored_keys().ok()?.remove(&model.provider)
        });
    match api {
        "anthropic" => {
            let mut provider =
                anthropic::Anthropic::new(model.clone(), base, key.unwrap_or_default());
            provider.cache_ttl = config.anthropic.cache_ttl;
            provider.bearer = model.provider != "anthropic";
            Ok(Box::new(provider))
        }
        "openai-responses" => Ok(Box::new(openai_responses::OpenAiResponses::new(
            model.clone(),
            base,
            key,
        ))),
        "openai-chat" => Ok(Box::new(openai_chat::OpenAiChat::new(
            model.clone(),
            base,
            key,
        ))),
        _ => Err(ProviderError::new("unsupported provider API")),
    }
}

#[cfg(test)]
mod tests;
