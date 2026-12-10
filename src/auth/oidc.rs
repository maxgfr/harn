use super::{Engine, Result, Store, URL_SAFE_NO_PAD, atomic_write, error, now, transport};
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::{Value, json};
use std::{fs, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

fn decode(s: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| error("invalid ID token encoding"))
}
fn json_part(s: &str) -> Result<Value> {
    serde_json::from_slice(&decode(s)?).map_err(|_| error("invalid ID token JSON"))
}
fn select(keys: &Value, kid: &str) -> Option<Value> {
    keys["keys"]
        .as_array()?
        .iter()
        .find(|k| {
            k["kid"] == kid
                && k["kty"] == "RSA"
                && k.get("alg").is_none_or(|v| v == "RS256")
                && k.get("use").is_none_or(|v| v == "sig")
                && k.get("key_ops").is_none_or(|v| {
                    v.as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op == "verify"))
                })
        })
        .cloned()
}
fn cached_key(path: &Path, issuer: &str, kid: &str, timestamp: u64) -> Option<Value> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    const MAX_CACHE: u64 = 1024 * 1024;
    if !metadata.is_file() || metadata.len() > MAX_CACHE {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_CACHE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_CACHE {
        return None;
    }
    let cache: Value = serde_json::from_slice(&bytes).ok()?;
    if cache["issuer"] != issuer || timestamp.checked_sub(cache["fetched"].as_u64()?)? >= 3600 {
        return None;
    }
    select(&cache["jwks"], kid)
}

/// A transport failure, as opposed to a token that failed verification.
pub(super) const KEYS_UNAVAILABLE: &str = "could not retrieve OpenID signing keys";

fn key(agent: &ureq::Agent, store: &Store, kid: &str) -> Result<Value> {
    let path = store.root.join("oidc-keys.json");
    let base = transport::auth_base();
    if let Some(key) = cached_key(&path, &base, kid, now()) {
        return Ok(key);
    }
    let get =
        |url: &str| transport::get_with(agent, url, None).map_err(|_| error(KEYS_UNAVAILABLE));
    let discovery = get(&format!("{base}/.well-known/openid-configuration"))?;
    let uri = discovery["jwks_uri"]
        .as_str()
        .filter(|s| s.starts_with(&format!("{base}/")) && discovery["issuer"] == transport::ISSUER)
        .ok_or_else(|| error("invalid OpenID discovery metadata"))?;
    let keys = get(uri)?;
    let key = select(&keys, kid).ok_or_else(|| error("unknown ID token signing key"))?;
    // A verified online key remains usable if the optional cache cannot be saved.
    let _ = atomic_write(
        &path,
        json!({"issuer":base,"fetched":now(),"jwks":keys})
            .to_string()
            .as_bytes(),
    );
    Ok(key)
}

pub(super) fn validate(
    agent: &ureq::Agent,
    store: &Store,
    token: &str,
    client: &str,
    nonce: Option<&str>,
) -> Result<Value> {
    let (signed, sig) = token
        .rsplit_once('.')
        .ok_or_else(|| error("invalid ID token"))?;
    let (header, payload) = signed
        .split_once('.')
        .ok_or_else(|| error("invalid ID token"))?;
    let header = json_part(header)?;
    if header["alg"] != "RS256" {
        return Err(error("ID token requires RS256"));
    }
    let kid = header["kid"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error("missing ID token signing key ID"))?;
    let jwk = key(agent, store, kid)?;
    let component = |name: &str| {
        decode(
            jwk[name]
                .as_str()
                .ok_or_else(|| error("invalid OpenID signing key"))?,
        )
    };
    RsaPublicKeyComponents {
        n: component("n")?,
        e: component("e")?,
    }
    .verify(
        &RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(sig)?,
    )
    .map_err(|_| error("invalid ID token signature"))?;
    claims(json_part(payload)?, client, nonce, now())
}
pub(super) fn check_continuity(account: &mut super::Account, new: &Value) -> Result<()> {
    // Older credential files retain the previous ID token but no separate nonce.
    let previous = account
        .id_token
        .split('.')
        .nth(1)
        .and_then(|part| json_part(part).ok());
    if let Some(old) = previous {
        let audiences = |v: &Value| -> std::collections::BTreeSet<String> {
            v.as_str()
                .into_iter()
                .chain(v.as_array().into_iter().flatten().filter_map(Value::as_str))
                .map(str::to_owned)
                .collect()
        };
        if audiences(&old["aud"]) != audiences(&new["aud"]) {
            return Err(error("replacement ID token audience changed"));
        }
        if account.identity_nonce.is_none() {
            account.identity_nonce = old["nonce"].as_str().map(str::to_owned);
        }
    }
    if new.get("nonce").is_some()
        && (new["nonce"].as_str().is_none()
            || new["nonce"].as_str() != account.identity_nonce.as_deref())
    {
        return Err(error("replacement ID token nonce mismatch"));
    }
    Ok(())
}

fn claims(claims: Value, client: &str, nonce: Option<&str>, timestamp: u64) -> Result<Value> {
    if claims["iss"] != transport::ISSUER {
        return Err(error("ID token issuer mismatch"));
    }
    if claims["aud"] != client
        && !claims["aud"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == client))
    {
        return Err(error("ID token audience mismatch"));
    }
    if claims.get("azp").is_some_and(|azp| azp != client)
        || (claims["aud"].as_array().is_some_and(|a| a.len() > 1) && claims["azp"] != client)
    {
        return Err(error("ID token authorized party mismatch"));
    }
    if claims["iat"]
        .as_u64()
        .is_none_or(|t| t > timestamp.saturating_add(60))
    {
        return Err(error("invalid ID token issuance time"));
    }
    if claims["exp"].as_u64().is_none_or(|v| v <= timestamp) {
        return Err(error("ID token expired"));
    }
    if nonce.is_some_and(|n| claims["nonce"] != n) {
        return Err(error("ID token nonce mismatch"));
    }
    if claims["sub"].as_str().is_none_or(str::is_empty) {
        return Err(error("ID token missing subject"));
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_keys_expire_and_require_matching_issuer_and_usage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys");
        let keys = json!({"keys":[{"kid":"k", "kty":"RSA","key_ops":["verify"]},{"kid":"e","kty":"RSA","key_ops":["encrypt"]}]});
        fs::write(
            &path,
            json!({"issuer":"issuer","fetched":100,"jwks":keys}).to_string(),
        )
        .unwrap();
        assert!(cached_key(&path, "issuer", "k", 3699).is_some());
        assert!(cached_key(&path, "issuer", "k", 3700).is_none());
        assert!(cached_key(&path, "issuer", "unknown", 100).is_none());
        assert!(cached_key(&path, "other", "k", 100).is_none());
        assert!(cached_key(&path, "issuer", "e", 100).is_none());
    }
}
