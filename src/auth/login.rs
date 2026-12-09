use super::{
    Account, Engine, PLAN_SCOPE, RESOURCE, Result, Store, URL_SAFE_NO_PAD, error, plan_disabled,
    post, random, token_endpoint, transport::auth_base,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Write,
    net::TcpListener,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const DYNAMIC: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                (bytes.next()? as char).to_digit(16)? as u8 * 16
                    + (bytes.next()? as char).to_digit(16)? as u8
            }
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

fn authorize_url(fields: &[(&str, &str)]) -> String {
    let query = fields
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}/api/accounts/authorize?{query}", auth_base())
}

fn callback_fields(target: &str, state: &str) -> Result<BTreeMap<String, String>> {
    let (path, query) = target
        .split_once('?')
        .ok_or_else(|| error("invalid OAuth callback"))?;
    if path != "/auth/callback" {
        return Err(error("invalid OAuth callback path"));
    }
    let mut fields = BTreeMap::new();
    for pair in query.split('&') {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| error("invalid OAuth callback parameter"))?;
        let key = decode(key).ok_or_else(|| error("invalid OAuth callback encoding"))?;
        let value = decode(value).ok_or_else(|| error("invalid OAuth callback encoding"))?;
        if fields.insert(key, value).is_some() {
            return Err(error("duplicate OAuth callback parameter"));
        }
    }
    if fields.get("state").map(String::as_str) != Some(state) {
        return Err(error("OAuth callback state mismatch"));
    }
    Ok(fields)
}

fn callback(target: &str, state: &str, existing: Option<&str>) -> Result<(String, String)> {
    let fields = callback_fields(target, state)?;
    if let Some(e) = fields.get("error") {
        return Err(if e == "access_denied" {
            plan_disabled()
        } else {
            error("ChatGPT authorization failed")
        });
    }
    let returned = fields.get("client_id").map(String::as_str);
    let client = match existing {
        Some(saved) if returned.is_none() || returned == Some(saved) => saved,
        Some(_) => return Err(error("OAuth callback client ID mismatch")),
        None => returned
            .filter(|s| !s.is_empty() && *s != DYNAMIC)
            .ok_or_else(|| error("registration did not return an issued client ID"))?,
    };
    let code = fields
        .get("code")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error("OAuth callback missing code"))?;
    Ok((code.clone(), client.into()))
}

fn wait_callback(
    listener: TcpListener,
    state: &str,
    existing: Option<&str>,
) -> Result<(String, String)> {
    listener
        .set_nonblocking(true)
        .map_err(|_| error("could not configure OAuth listener"))?;
    let deadline = Instant::now() + Duration::from_secs(600);
    while Instant::now() < deadline {
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(_) => return Err(error("OAuth callback listener failed")),
        };
        let _ = stream.set_nonblocking(false);
        let until = deadline.min(Instant::now() + Duration::from_secs(3));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let mut bytes = vec![];
        let mut chunk = [0; 1024];
        use std::io::Read;
        let mut complete = false;
        while bytes.len() < 16384 && Instant::now() < until {
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
                break;
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            }
            if bytes.windows(4).any(|w| w == b"\r\n\r\n") || bytes.windows(2).any(|w| w == b"\n\n")
            {
                complete = true;
                break;
            }
        }
        let line = std::str::from_utf8(&bytes)
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("");
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let is_callback = complete
            && target.split('?').next() == Some("/auth/callback")
            && line.starts_with("GET ")
            && matches!(
                line.split_whitespace().nth(2),
                Some("HTTP/1.1" | "HTTP/1.0")
            );
        let result = callback(target, state, existing);
        let accepted = is_callback && result.is_ok();
        let status = if accepted {
            "200 OK"
        } else {
            "400 Bad Request"
        };
        let page = if accepted {
            "<html><body>Authorization received. You can close this tab.</body></html>"
        } else {
            "<html><body>Authorization callback rejected. You can close this tab.</body></html>"
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        if accepted
            || (is_callback
                && callback_fields(target, state).is_ok_and(|fields| fields.contains_key("error")))
        {
            return result;
        }
    }
    Err(error("timed out waiting for ChatGPT sign-in"))
}

pub fn login(
    store: &Store,
    selector: Option<&str>,
    new_account: bool,
    no_browser: bool,
) -> Result<()> {
    let host = store.host_id()?;
    let data = store.load()?;
    let existing = if new_account || (selector.is_none() && data.accounts.is_empty()) {
        None
    } else {
        Some(data.accounts[data.select(selector)?].clone())
    };
    let client = existing.as_ref().map_or(DYNAMIC, |a| a.client_id.as_str());
    let listener = TcpListener::bind("127.0.0.1:1455")
        .or_else(|_| TcpListener::bind("127.0.0.1:0"))
        .map_err(|_| error("could not bind OAuth loopback listener"))?;
    let redirect = format!(
        "http://127.0.0.1:{}/auth/callback",
        listener
            .local_addr()
            .map_err(|_| error("could not read callback port"))?
            .port()
    );
    let state = random()?;
    let nonce = random()?;
    let verifier = random()?;
    let challenge = challenge(&verifier);
    let mut fields = vec![
        ("client_id", client),
        ("ext_agent_host_id", host.as_str()),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("scope", SCOPE),
        ("resource", RESOURCE),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ];
    if let Some(a) = &existing {
        if !a.email.is_empty() {
            fields.push(("login_hint", &a.email));
        }
        if !a.scopes.iter().any(|s| s == PLAN_SCOPE) {
            fields.push(("prompt", "consent"));
        }
    } else {
        fields.push(("agent_name_hint", "harn"));
    }
    let url = authorize_url(&fields);
    eprintln!("Continue with ChatGPT in your browser:\n{}", url);
    if !no_browser {
        let browser = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = Command::new(browser)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    let (code, issued) = wait_callback(
        listener,
        &state,
        existing.as_ref().map(|a| a.client_id.as_str()),
    )?;
    let token = post(
        &token_endpoint(),
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &issued),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
            ("resource", RESOURCE),
        ],
    )
    .map_err(|e| e.into_provider("ChatGPT code exchange failed; run harn login chatgpt again"))?;
    let id = token["id_token"]
        .as_str()
        .ok_or_else(|| error("token response missing ID token"))?;
    let claims =
        super::oidc::validate(&super::transport::agent(), store, id, &issued, Some(&nonce))?;
    let sub = claims["sub"].as_str().unwrap_or_default();
    if existing.as_ref().is_some_and(|a| a.sub != sub) {
        return Err(error("signed in as a different account; use --new-account"));
    }
    let _lock = store.lock()?;
    let mut data = store.load()?;
    let index = data
        .accounts
        .iter()
        .position(|a| a.client_id == issued && a.sub == sub);
    let email = claims["email"].as_str().unwrap_or_default().to_owned();
    let label = index
        .map(|i| data.accounts[i].label.clone())
        .unwrap_or_else(|| {
            format!(
                "{}#{}",
                if email.is_empty() { "chatgpt" } else { &email },
                data.accounts.len() + 1
            )
        });
    let mut account = Account {
        label,
        email,
        sub: sub.into(),
        identity_nonce: Some(nonce),
        client_id: issued,
        id_token: id.into(),
        ..Default::default()
    };
    let plan = token["scope"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .any(|s| s == PLAN_SCOPE);
    if plan
        || token["refresh_token"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        account.apply(&token, true)?;
    } else {
        account.scopes = token["scope"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
    }
    let label = account.label.clone();
    let i = index.unwrap_or(data.accounts.len());
    if i == data.accounts.len() {
        data.accounts.push(account);
    } else {
        data.accounts[i] = account;
    }
    data.active = Some(i);
    store.save(&data)?;
    eprintln!("ChatGPT account: {}", crate::terminal::stderr(&label));
    if plan { Ok(()) } else { Err(plan_disabled()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn callback_validation() {
        assert_eq!(
            callback(
                "/auth/callback?code=a%2Bb&state=s&client_id=issued",
                "s",
                None
            )
            .unwrap(),
            ("a+b".into(), "issued".into())
        );
        assert!(callback("/auth/callback?code=a&state=s", "s", Some("issued")).is_ok());
        for target in [
            "/auth/callback?code=a&state=wrong&client_id=issued",
            "/auth/callback?error=access_denied&state=s",
            "/auth/callback?code=a&state=s&client_id=wrong",
            "/auth/callback?code=a&state=s&state=s",
        ] {
            assert!(callback(target, "s", Some("issued")).is_err());
        }
        assert!(callback("/auth/callback?code=a&state=s", "s", None).is_err());
    }
}
