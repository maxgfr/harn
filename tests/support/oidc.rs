use super::*;
use aws_lc_rs::{
    rand::SystemRandom,
    rsa::{KeyPair, KeySize},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use std::net::TcpStream;

fn signed(key: &KeyPair, kid: &str, claims: &Value) -> String {
    let encoded = format!(
        "{}.{}",
        B64.encode(json!({"alg":"RS256","kid":kid}).to_string()),
        B64.encode(claims.to_string())
    );
    let mut sig = vec![0; key.public_modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        encoded.as_bytes(),
        &mut sig,
    )
    .unwrap();
    format!("{encoded}.{}", B64.encode(sig))
}
// The public key produced by the test signer is a PKCS#1 DER sequence of
// two unsigned integers. Extract their bytes for the mock issuer's JWK.
fn der_field<'a>(input: &mut &'a [u8], tag: u8) -> &'a [u8] {
    assert_eq!(input[0], tag);
    let len = input[1];
    *input = &input[2..];
    let size = if len < 128 {
        len as usize
    } else {
        let (bytes, rest) = input.split_at((len & 127) as usize);
        *input = rest;
        bytes.iter().fold(0usize, |acc, &b| acc * 256 + b as usize)
    };
    let (value, rest) = input.split_at(size);
    *input = rest;
    value
}
fn keys(key: &KeyPair, kid: &str) -> String {
    let mut der = key.public_key().as_ref();
    let mut integers = der_field(&mut der, 0x30);
    let n = der_field(&mut integers, 2);
    let e = der_field(&mut integers, 2);
    json!({"keys":[{"kty":"RSA","alg":"RS256","kid":kid,
        "n":B64.encode(n.strip_prefix(&[0]).unwrap_or(n)), "e":B64.encode(e)}]})
    .to_string()
}
fn discovery(base: &str) -> String {
    json!({"issuer":"https://auth.openai.com","jwks_uri":format!("{base}/keys")}).to_string()
}
fn claims() -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({"iss":"https://auth.openai.com","aud":"issued","sub":"subject","iat":now,"exp":now+3000})
}

#[test]
fn refresh_verifies_rotating_keys_and_identity_before_saving() {
    let dir = tempfile::tempdir().unwrap();
    let signer = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let wrong = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let mut old = claims();
    old["nonce"] = json!("original");
    for variant in [
        "valid",
        "signature",
        "subject",
        "expired",
        "issuer",
        "issued",
        "audience",
        "nonce",
    ] {
        account(&dir, false);
        let mut saved = auth_file(&dir);
        saved["chatgpt"]["accounts"][0]["id_token"] = json!(signed(&signer, "old", &old));
        fs::write(dir.path().join("auth.json"), saved.to_string()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        // A fresh cache with an unknown kid must still trigger discovery.
        fs::write(dir.path().join("oidc-keys.json"),json!({"issuer":base,"fetched":old["iat"],"jwks":serde_json::from_str::<Value>(&keys(&signer,"old")).unwrap()}).to_string()).unwrap();
        let mut claim = claims();
        match variant {
            "issuer" => claim["iss"] = json!("elsewhere"),
            "issued" => claim["iat"] = json!(u64::MAX),
            "subject" => claim["sub"] = json!("different"),
            "expired" => claim["exp"] = json!(1),
            "audience" => {
                claim["aud"] = json!(["issued", "another"]);
                claim["azp"] = json!("issued");
            }
            "nonce" => claim["nonce"] = json!("different"),
            _ => {}
        }
        let mut token: Value = serde_json::from_str(&response_token()).unwrap();
        token["id_token"] = json!(signed(
            if variant == "signature" {
                &wrong
            } else {
                &signer
            },
            "next",
            &claim
        ));
        let mut replies = vec![
            (200, token.to_string()),
            (200, discovery(&base)),
            (200, keys(&signer, "next")),
        ];
        if variant == "valid" {
            replies.push((200, json!({"models":[]}).to_string()));
        }
        let (_, server) = server_with_listener(listener, replies);
        let out = run(&dir, &base, &["models", "chatgpt"]);
        assert_eq!(
            out.status.success(),
            variant == "valid",
            "{variant}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let requests = server.join().unwrap();
        assert!(
            requests[1]
                .line
                .contains("/.well-known/openid-configuration")
        );
        assert!(
            !requests[2]
                .headers
                .to_lowercase()
                .contains("authorization:")
        );
        let after = auth_file(&dir);
        if variant == "valid" {
            assert_eq!(
                after["chatgpt"]["accounts"][0]["id_token"],
                token["id_token"]
            );
        } else {
            assert_eq!(after, saved);
        }
    }
}

#[test]
fn returning_login_uses_safe_browser_url_and_retains_identity_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let opener = dir.path().join(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    fs::write(
        &opener,
        "#!/bin/sh\nprintf '%s' \"$1\" > \"$HARN_HOME/opened\"\n",
    )
    .unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harn"))
        .env("HARN_HOME", dir.path())
        .env("PATH", dir.path())
        .env("HARN_TEST_LOOPBACK", "1")
        .env("HARN_TEST_OPENAI_ORIGIN", &base)
        .args(["login", "chatgpt"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut prefix = String::new();
    stderr.read_line(&mut prefix).unwrap();
    let mut url = String::new();
    stderr.read_line(&mut url).unwrap();
    let url = url.trim();
    let field = |key: &str| {
        url.split_once('?')
            .unwrap()
            .1
            .split('&')
            .filter_map(|s| s.split_once('='))
            .find(|p| p.0 == key)
            .unwrap()
            .1
    };
    let port = field("redirect_uri")
        .split("%3A")
        .last()
        .unwrap()
        .split("%2F")
        .next()
        .unwrap();
    let state = field("state");
    let signer = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let mut claim = claims();
    claim["nonce"] = json!(field("nonce"));
    let token = json!({"id_token":signed(&signer,"initial",&claim),"scope":"openid"});
    let (_, server) = server_with_listener(
        listener,
        vec![
            (200, token.to_string()),
            (200, discovery(&base)),
            (200, keys(&signer, "initial")),
        ],
    );
    for (state, status) in [("unrelated", "400"), (state, "200")] {
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        write!(
            stream,
            "GET /auth/callback?state={state}&code=issued-code HTTP/1.1\r\nHost: localhost\r\n\r\n"
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with(&format!("HTTP/1.1 {status}")));
    }
    assert!(!child.wait().unwrap().success()); // Additional plan consent is required.
    server.join().unwrap();
    assert_eq!(fs::read_to_string(dir.path().join("opened")).unwrap(), url);
    assert!(!url.contains("id_token") && !url.contains("fake-id"));
    let status = run(&dir, &base, &["doctor"]);
    let stdout = String::from_utf8_lossy(&status.stdout);
    assert!(stdout.contains("✓ ChatGPT sign-in") && stdout.contains("✗ ChatGPT plan scope"));
    let out = run(&dir, &base, &["-m", "chatgpt/test", "hello"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("plan usage is not enabled"));
    assert!(run(&dir, &base, &["logout", "chatgpt"]).status.success());
    assert!(
        String::from_utf8_lossy(&run(&dir, &base, &["doctor"]).stdout)
            .contains("✗ ChatGPT sign-in")
    );
}
