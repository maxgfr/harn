use super::{
    Account, Engine, PLAN_SCOPE, RESOURCE, Result, Store, URL_SAFE_NO_PAD, error, now,
    plan_disabled, post, random, token_endpoint, transport::auth_base,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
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

fn callback(target: &str, state: &str, existing: Option<&str>) -> Result<(String, String)> {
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
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut line = String::new();
        use std::io::Read;
        let read = {
            let mut reader = BufReader::new((&mut stream).take(16384));
            let result = reader.read_line(&mut line);
            let mut header = String::new();
            while matches!(reader.read_line(&mut header), Ok(n) if n > 0) {
                if header == "\r\n" || header == "\n" {
                    break;
                }
                header.clear();
            }
            result
        };
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let is_callback =
            target.split('?').next() == Some("/auth/callback") && line.starts_with("GET ");
        let result = callback(target, state, existing);
        let status = if result.is_ok() {
            "200 OK"
        } else {
            "400 Bad Request"
        };
        let page = if result.is_ok() {
            "<html><body>Authorization received. You can close this tab.</body></html>"
        } else {
            "<html><body>Authorization callback rejected. You can close this tab.</body></html>"
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        if read.is_ok() && is_callback {
            return result;
        }
    }
    Err(error("timed out waiting for ChatGPT sign-in"))
}

fn validate_id_token(
    token: &str,
    client: &str,
    nonce: &str,
    timestamp: u64,
    issuer: &str,
) -> Result<Value> {
    // Deliberate direct-token-endpoint exception: OIDC Core 3.1.3.7 permits
    // TLS server validation in place of signature verification for this flow.
    // Never accept an ID token from the callback or any other untrusted source.
    let parts: Vec<_> = token.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
        return Err(error("invalid ID token"));
    }
    let claims: Value = URL_SAFE_NO_PAD
        .decode(parts[1])
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| error("invalid ID token claims"))?;
    if claims["iss"] != issuer {
        return Err(error("ID token issuer mismatch"));
    }
    if claims["aud"] != client
        && !claims["aud"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == client))
    {
        return Err(error("ID token audience mismatch"));
    }
    if claims["exp"].as_u64().is_none_or(|v| v <= timestamp) {
        return Err(error("ID token expired"));
    }
    if claims["nonce"] != nonce {
        return Err(error("ID token nonce mismatch"));
    }
    if claims["sub"].as_str().is_none_or(str::is_empty) {
        return Err(error("ID token missing subject"));
    }
    Ok(claims)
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
    // Print a usable fallback URL without the ID token (account selector may appear).
    eprintln!(
        "Continue with ChatGPT in your browser:\n{}",
        authorize_url(&fields)
    );
    if !no_browser {
        if let Some(a) = &existing
            && !a.id_token.is_empty()
        {
            fields.push(("id_token_hint", &a.id_token));
        }
        let browser = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = Command::new(browser)
            .arg(authorize_url(&fields))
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
    let claims = validate_id_token(id, &issued, &nonce, now(), "https://auth.openai.com")?;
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
    store.save(data)?;
    eprintln!("ChatGPT account: {label}");
    if plan { Ok(()) } else { Err(plan_disabled()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pkce_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn claims() {
        let good = json!({"iss":"https://auth.openai.com","aud":["client"],"exp":200,"nonce":"nonce","sub":"sub"});
        let check = |v: &Value| {
            validate_id_token(
                &format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(v.to_string())),
                "client",
                "nonce",
                100,
                "https://auth.openai.com",
            )
        };
        assert!(check(&good).is_ok());
        for (key, value) in [
            ("iss", json!("wrong")),
            ("aud", json!(["wrong"])),
            ("nonce", json!("wrong")),
            ("exp", json!(100)),
            ("sub", json!("")),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(check(&bad).is_err());
        }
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
