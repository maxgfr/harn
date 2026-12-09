pub mod anthropic;
pub mod openai_chat;
pub mod openai_responses;
pub mod sse;

use crate::{
    config::Config,
    message::{Message, StopReason},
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
    transient: bool,
    no_retry: bool,
}

impl ProviderError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            status: None,
            body: None,
            retry_after: None,
            request_id: None,
            message: message.into(),
            transient: false,
            no_retry: false,
        }
    }

    pub fn retryable(&self) -> bool {
        !self.no_retry && (self.transient || matches!(self.status, Some(429 | 500..=599)))
    }

    pub(crate) fn stream_error(value: &Value) -> Self {
        let mut e = Self::new("provider reported a streaming error");
        let kind = value["type"]
            .as_str()
            .or(value["code"].as_str())
            .unwrap_or("");
        e.transient = matches!(
            kind,
            "overloaded_error" | "rate_limit_error" | "server_error" | "rate_limit_exceeded"
        );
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

// Do not format response bodies or transport details, which may echo credentials.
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
        Ok(())
    }
}
impl std::error::Error for ProviderError {}

pub fn with_retry<T>(
    cancel: &AtomicBool,
    mut attempt: impl FnMut() -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    for n in 0..=4 {
        let result = attempt();
        match result {
            Err(e) if n < 4 && e.retryable() && !cancel.load(Ordering::Relaxed) => {
                let delay = e.retry_after.unwrap_or(Duration::from_secs(1 << n));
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
fn retry_delay(value: &str, now: SystemTime) -> Option<Duration> {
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

fn streaming_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_resolve(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(300)))
        .timeout_per_write(Some(Duration::from_secs(300)))
        .build()
        .into()
}

pub(crate) fn http_post(
    url: &str,
    headers: &[(&str, &str)],
    body: &Value,
) -> Result<ureq::Body, ProviderError> {
    let agent = streaming_agent();
    let mut request = agent
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request.send(body.to_string()).map_err(|err| match err {
        ureq::Error::Io(e) => ProviderError::io(e),
        ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) => {
            let mut e = ProviderError::new("provider connection failed");
            e.transient = true;
            e
        }
        _ => ProviderError::new("provider request failed"),
    })?;
    if !response.status().is_success() {
        let mut err = ProviderError::new("provider request failed");
        err.status = Some(response.status().as_u16());
        err.request_id = response
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        err.retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| retry_delay(v, SystemTime::now()));
        err.body = response.body_mut().read_to_string().ok().map(|mut s| {
            for (name, secret) in headers {
                if (*name == "authorization" || *name == "x-api-key") && !secret.is_empty() {
                    s = s.replace(secret, "[redacted]");
                    if let Some(key) = secret.strip_prefix("Bearer ").filter(|k| !k.is_empty()) {
                        s = s.replace(key, "[redacted]");
                    }
                }
            }
            s
        });
        return Err(err);
    }
    Ok(response.into_body())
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
    use std::env;
    if model.provider == "chatgpt" {
        let session = crate::auth::Store::default().session(account)?;
        return Ok(Box::new(openai_responses::OpenAiResponses::chatgpt(
            model.clone(),
            crate::auth::api_base(),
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
            "ollama" => ("openai-chat", "http://localhost:11434/v1".into(), None),
            "lmstudio" => ("openai-chat", "http://localhost:1234/v1".into(), None),
            _ => return Err(ProviderError::new("unknown model provider")),
        }
    };
    let key = key_env
        .map(|name| {
            env::var(name)
                .ok()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ProviderError::new(format!("missing environment variable {name}")))
        })
        .transpose()?;
    match api {
        "anthropic" => Ok(Box::new(anthropic::Anthropic::new(
            model.clone(),
            base,
            key.unwrap_or_default(),
        ))),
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
mod tests {
    use super::*;
    #[test]
    fn retry_status_and_header() {
        let mut err = ProviderError::new("retry");
        err.status = Some(429);
        err.retry_after = Some(Duration::ZERO);
        let mut count = 0;
        let result = with_retry(&AtomicBool::new(false), || {
            count += 1;
            Err::<(), _>(err.clone())
        });
        assert!(result.is_err());
        assert_eq!(count, 5);
        err.status = Some(401);
        assert!(!err.retryable());
        assert_eq!(retry_delay("5", UNIX_EPOCH), Some(Duration::from_secs(5)));
        assert_eq!(
            retry_delay("Thu, 01 Jan 1970 00:00:05 GMT", UNIX_EPOCH),
            Some(Duration::from_secs(5))
        );
        assert!(retry_delay("bad", UNIX_EPOCH).is_none());
    }

    #[test]
    fn streaming_timeouts_are_idle_not_total() {
        let agent = streaming_agent();
        let config = agent.config();
        assert_eq!(config.timeouts().connect, Some(Duration::from_secs(30)));
        assert_eq!(config.timeout_per_read(), Some(Duration::from_secs(300)));
        assert_eq!(config.timeouts().global, None);
        assert_eq!(config.timeouts().recv_body, None);
        let timeout = ProviderError::io(ureq::Error::Timeout(ureq::Timeout::PerRead).into_io());
        assert!(timeout.retryable());
        assert!(timeout.to_string().contains("timed out"));
    }

    #[test]
    fn model_ref_parsing() {
        let model: ModelRef = "openrouter/anthropic/claude-sonnet".parse().unwrap();
        assert_eq!(model.provider, "openrouter");
        assert_eq!(model.model, "anthropic/claude-sonnet");
        for bad in ["", "openai", "/model", "openai/"] {
            assert!(bad.parse::<ModelRef>().is_err());
        }
    }
}
