use super::{Account, ProviderError};
use serde_json::Value;
use std::{thread, time::Duration};

pub(super) fn auth_base() -> String {
    std::env::var("HARN_OPENAI_AUTH_BASE")
        .unwrap_or_else(|_| "https://auth.openai.com".into())
        .trim_end_matches('/')
        .into()
}

pub(super) fn token_endpoint() -> String {
    format!("{}/api/accounts/oauth/token", auth_base())
}

pub(super) struct Failure {
    pub status: Option<u16>,
    pub terminal: bool,
}

impl Failure {
    pub fn into_provider(self, message: &str) -> ProviderError {
        let mut e = ProviderError::new(message);
        e.status = self.status;
        e
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn response(
    result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, Failure> {
    let mut res = result.map_err(|_| Failure {
        status: None,
        terminal: false,
    })?;
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_string().map_err(|_| Failure {
        status: Some(status),
        terminal: false,
    })?;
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
    })
}

pub(super) fn post(url: &str, fields: &[(&str, &str)]) -> Result<Value, Failure> {
    response(agent().post(url).send_form(fields.iter().copied()))
}

pub(super) fn get(url: &str, token: Option<&str>) -> Result<Value, Failure> {
    let mut req = agent().get(url);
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
            let endpoint = v["revocation_endpoint"].as_str().ok_or(Failure {
                status: Some(400),
                terminal: false,
            })?;
            // Do not send credentials to an unrelated origin from discovery.
            if !endpoint.starts_with(&format!("{}/", auth_base())) {
                return Err(Failure {
                    status: Some(400),
                    terminal: false,
                });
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
