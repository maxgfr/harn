use super::{ProviderError, retry_delay};
use serde_json::Value;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime},
};

pub(super) fn streaming_agent(loopback: bool) -> ureq::Agent {
    let mut builder = ureq::Agent::config_builder();
    if loopback {
        builder = builder.proxy(None);
    }
    builder
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_resolve(Some(Duration::from_secs(3)))
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_per_read(Some(Duration::from_secs(300)))
        .timeout_per_write(Some(Duration::from_secs(300)))
        .build()
        .into()
}

pub(super) fn with_http<T>(
    loopback: bool,
    cancel: &AtomicBool,
    run: impl FnOnce(&ureq::Agent) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    with_cancel(streaming_agent(loopback), cancel, run)
}
pub(crate) fn with_cancel<T>(
    agent: ureq::Agent,
    cancel: &AtomicBool,
    run: impl FnOnce(&ureq::Agent) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    thread::scope(|scope| {
        let (done, rx) = std::sync::mpsc::channel::<()>();
        let transport = agent.clone();
        scope.spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(25))
            {
                if cancel.load(Ordering::Acquire) {
                    transport.shutdown();
                    break;
                }
            }
        });
        let result = run(&agent);
        drop(done);
        result
    })
}

pub(crate) fn http_post(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<ureq::Body, ProviderError> {
    let mut request = agent
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request.send(body).map_err(|err| match err {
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
        use std::io::Read;
        let mut bytes = Vec::new();
        if response
            .body_mut()
            .as_reader()
            .take(64 * 1024)
            .read_to_end(&mut bytes)
            .is_ok()
        {
            let raw = String::from_utf8_lossy(&bytes);
            let parsed = serde_json::from_slice::<Value>(&bytes).ok();
            let detail = parsed
                .as_ref()
                .and_then(|v| v["error"]["message"].as_str())
                .unwrap_or(&raw);
            let detail: String = redact(detail, headers).chars().take(300).collect();
            if !detail.trim().is_empty() {
                err.detail = Some(detail.trim().into());
            }
            err.body = Some(redact(&raw, headers));
        }
        return Err(err);
    }
    Ok(response.into_body())
}

// Scrub the actual credentials as well as common credential formats in diagnostics
// forwarded by gateways. Redact before taking a display-length prefix.
fn redact(text: &str, headers: &[(&str, &str)]) -> String {
    let mut clean = text.to_owned();
    for &(name, value) in headers {
        if name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("x-api-key") {
            let secret = value.strip_prefix("Bearer ").unwrap_or(value);
            if !secret.is_empty() {
                clean = clean.replace(secret, "[redacted]");
            }
        }
    }
    let delimiter =
        |c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_' | '.' | '~' | '/' | '+');
    let mut rest = clean.as_str();
    let mut out = String::new();
    let mut secret_next = false;
    while !rest.is_empty() {
        let start = rest.find(|c| !delimiter(c)).unwrap_or(rest.len());
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(delimiter).unwrap_or(rest.len());
        let word = &rest[..end];
        if word.eq_ignore_ascii_case("bearer") {
            out.push_str(word);
            secret_next = true;
        } else if secret_next || word.starts_with("sk-") {
            out.push_str("[redacted]");
            secret_next = false;
        } else {
            out.push_str(word);
            secret_next = [
                "key",
                "x-api-key",
                "api_key",
                "api-key",
                "apikey",
                "access_token",
                "refresh_token",
            ]
            .iter()
            .any(|label| word.eq_ignore_ascii_case(label));
        }
        rest = &rest[end..];
    }
    out
}
