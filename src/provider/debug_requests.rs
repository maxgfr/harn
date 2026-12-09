//! Optional diagnostics for model requests. Authentication traffic never enters this module.
use serde_json::{Value, json};
use std::{
    fs::DirBuilder,
    io::{self, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const REDACTED: &str = "[redacted]";

fn sensitive_field(field: &str) -> bool {
    let name = field.to_ascii_lowercase().replace(['-', '_'], "");
    name.ends_with("token")
        || name.ends_with("apikey")
        || name.ends_with("password")
        || name.ends_with("secret")
        || name.ends_with("credential")
        || matches!(
            name.as_str(),
            "key"
                | "authorization"
                | "cookie"
                | "setcookie"
                | "secretkey"
                | "privatekey"
                | "signature"
                | "encryptedcontent"
                | "encryptedfunctionargs"
        )
}

fn token_like(word: &str) -> bool {
    let parts = word.split(|c: char| !c.is_ascii_alphanumeric() && !"-_".contains(c));
    parts.filter(|part| !part.is_empty()).any(|part| {
        [
            "sk-",
            "sk_",
            "ghp_",
            "gho_",
            "ghs_",
            "ghu_",
            "github_pat_",
            "glpat-",
            "hf_",
            "xox",
            "eyJ",
            "AKIA",
            "ASIA",
        ]
        .iter()
        .any(|prefix| part.starts_with(prefix))
            || part.len() >= 32
    }) || (word.len() >= 32
        && !word.contains('.')
        && word.bytes().any(|b| b.is_ascii_uppercase())
        && word.bytes().any(|b| b.is_ascii_digit()))
}

fn clean_text(value: &str, headers: &[(&str, &str)]) -> String {
    // Drop credential assignments as a unit: quoted values and function
    // arguments encoded as nested JSON can contain spaces and punctuation.
    let lower = value.to_ascii_lowercase();
    if lower.contains("private key-----")
        || lower
            .match_indices("bearer")
            .any(|(i, _)| lower[i + 6..].starts_with(char::is_whitespace))
    {
        return REDACTED.into();
    }
    for (i, _) in value.match_indices(['=', ':']) {
        let key = value[..i]
            .trim_end_matches([' ', '\t', '"', '\'', '\\'])
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"-_".contains(c))
            .next()
            .unwrap_or("");
        if sensitive_field(key) {
            return REDACTED.into();
        }
    }
    let mut clean = value.to_owned();
    for &(name, value) in headers {
        if sensitive_field(name) {
            let secret = value.strip_prefix("Bearer ").unwrap_or(value);
            if !secret.is_empty() {
                clean = clean.replace(secret, REDACTED);
            }
        }
    }
    let mut result = String::new();
    let token_char = |c: char| c.is_ascii_alphanumeric() || "-_+/.=~".contains(c);
    // Keep the surrounding prompt visible when a tool output contains an opaque value.
    for segment in clean.split_inclusive(|c: char| !token_char(c)) {
        let word = segment.trim_end_matches(|c: char| !token_char(c));
        if token_like(word) {
            result.push_str(REDACTED);
            result.push_str(&segment[word.len()..]);
        } else {
            result.push_str(segment);
        }
    }
    result
}

fn sanitize(value: &mut Value, headers: &[(&str, &str)]) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(|v| sanitize(v, headers)),
        Value::Object(map) => {
            for (key, mut v) in std::mem::take(map) {
                if sensitive_field(&key) {
                    v = Value::String(REDACTED.into());
                } else {
                    sanitize(&mut v, headers);
                }
                map.insert(clean_text(&key, headers), v);
            }
        }
        Value::String(text) => *text = clean_text(text, headers),
        _ => {}
    }
}

pub(super) fn write(
    dir: &Path,
    body: &str,
    headers: &[(&str, &str)],
    names: impl Iterator<Item = impl AsRef<str>>,
) -> io::Result<()> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let mut body: Value = serde_json::from_str(body)?;
    sanitize(&mut body, headers);
    let mut names: Vec<_> = names.map(|n| n.as_ref().to_owned()).collect();
    names.sort_unstable();
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), &json!({"headers":names,"body":body}))?;
    tmp.write_all(b"\n")?;
    loop {
        let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("request-{}-{n:06}.json", std::process::id()));
        match tmp.persist_noclobber(path) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_nested_and_encoded_arguments_are_redacted() {
        let mut v = json!({
            "nested":[{"accessToken":"short"}, {"encrypted_content":"opaque"}],
            "arguments":r#"{"API_KEY":"value with spaces"}"#,
            "output":"header: Bearer abc",
            "model":"gpt-6.2-sol",
            "instructions":"Project instructions\nVisit /Users/example/Documents/project/AGENTS.md\n",
            "max_tokens": 8192
        });
        sanitize(&mut v, &[]);
        for field in ["output", "arguments"] {
            assert_eq!(v[field], REDACTED);
        }
        assert_eq!(v["nested"][0]["accessToken"], REDACTED);
        assert_eq!(v["nested"][1]["encrypted_content"], REDACTED);
        assert_eq!(
            v["instructions"],
            "Project instructions\nVisit /Users/example/Documents/project/AGENTS.md\n"
        );
        assert_eq!(v["model"], "gpt-6.2-sol");
        assert_eq!(v["max_tokens"], 8192);
    }
}
