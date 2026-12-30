use super::{Account, ProviderError};
use serde_json::Value;
use std::{thread, time::Duration};

pub(super) const ISSUER: &str = "https://auth.openai.com";

// The binary integration fixtures use a numeric loopback listener with a fresh port.
fn loopback(value: &str) -> Option<String> {
    let port = value.strip_prefix("http://127.0.0.1:")?;
    let port: u16 = port.parse().ok()?;
    (port != 0 && value == format!("http://127.0.0.1:{port}")).then(|| value.to_owned())
}
fn test_origin() -> Option<String> {
    if std::env::var("HARN_TEST_LOOPBACK").as_deref() != Ok("1") {
        return None;
    }
    loopback(&std::env::var("HARN_TEST_OPENAI_ORIGIN").ok()?)
}
pub(super) fn auth_base() -> String {
    test_origin().unwrap_or_else(|| ISSUER.into())
}
pub(crate) fn resource_base() -> String {
    test_origin()
        .map(|base| format!("{base}/v1"))
        .unwrap_or_else(|| super::RESOURCE.into())
}

pub(super) fn token_endpoint() -> String {
    format!("{}/api/accounts/oauth/token", auth_base())
}

pub(super) struct Failure {
    pub status: Option<u16>,
    pub terminal: bool,
    pub retry_after: Option<Duration>,
}

impl Failure {
    fn new(status: Option<u16>) -> Self {
        Self {
            status,
            terminal: false,
            retry_after: None,
        }
    }

    pub fn into_provider(self, message: &str) -> ProviderError {
        let mut e = ProviderError::new(message);
        e.status = self.status;
        e.retry_after = self.retry_after;
        // Without a status the server was never reached.
        e.set_transient(self.status.is_none());
        e
    }
}

pub(super) fn agent() -> ureq::Agent {
    let mut builder = ureq::Agent::config_builder();
    if test_origin().is_some() {
        builder = builder.proxy(None);
    }
    builder
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_resolve(Some(Duration::from_secs(10)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn response(
    result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, Failure> {
    let mut res = result.map_err(|_| Failure::new(None))?;
    let status = res.status().as_u16();
    let retry_after = res
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| crate::provider::retry_delay(v, std::time::SystemTime::now()));
    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|_| Failure::new(Some(status)))?;
    let json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(json);
    }
    let code = json["error"]
        .as_str()
        .or(json["error"]["code"].as_str())
        .unwrap_or_default();
    let terminal = matches!(
        code,
        "invalid_grant"
            | "refresh_token_expired"
            | "refresh_token_reused"
            | "refresh_token_invalidated"
            | "token_expired"
            | "invalid_refresh_token"
    );
    Err(Failure {
        status: Some(status),
        terminal,
        retry_after,
    })
}

pub(super) fn post(url: &str, fields: &[(&str, &str)]) -> Result<Value, Failure> {
    post_with(&agent(), url, fields)
}
pub(super) fn post_with(
    agent: &ureq::Agent,
    url: &str,
    fields: &[(&str, &str)],
) -> Result<Value, Failure> {
    response(agent.post(url).send_form(fields.iter().copied()))
}

pub(super) fn get(url: &str, token: Option<&str>) -> Result<Value, Failure> {
    get_with(&agent(), url, token)
}
pub(super) fn get_with(
    agent: &ureq::Agent,
    url: &str,
    token: Option<&str>,
) -> Result<Value, Failure> {
    let mut req = agent.get(url);
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    response(req.call())
}

pub(super) fn revoke(account: &Account) -> bool {
    for attempt in 0..3 {
        let result = get(
            &format!("{}/.well-known/openid-configuration", auth_base()),
            None,
        )
        .and_then(|v| {
            let endpoint = v["revocation_endpoint"]
                .as_str()
                .ok_or(Failure::new(Some(400)))?;
            // Do not send credentials to an unrelated origin from discovery.
            if !endpoint.starts_with(&format!("{}/", auth_base())) {
                return Err(Failure::new(Some(400)));
            }
            post(
                endpoint,
                &[
                    ("token", &account.refresh_token),
                    ("token_type_hint", "refresh_token"),
                    ("client_id", &account.client_id),
                ],
            )
        });
        match result {
            Ok(_) => return true,
            Err(e) if e.status.is_some_and(|s| s < 500) => return false,
            Err(_) if attempt < 2 => thread::sleep(Duration::from_secs(attempt + 1)),
            Err(_) => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_numeric_loopback_test_origins() {
        assert!(loopback("http://127.0.0.1:9080").is_some());
        for v in [
            "http://localhost:80",
            "http://127.0.0.1:80@other",
            "http://127.0.0.1:99/path",
            "http://127.0.0.1:0",
            "https://example.org",
        ] {
            assert!(loopback(v).is_none());
        }
    }
}
