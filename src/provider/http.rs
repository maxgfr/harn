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
    body: &Value,
) -> Result<ureq::Body, ProviderError> {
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
