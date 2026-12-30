use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Request {
    line: String,
    headers: String,
    body: String,
}

fn server(responses: Vec<(u16, String)>) -> (String, thread::JoinHandle<Vec<Request>>) {
    server_with_listener(TcpListener::bind("127.0.0.1:0").unwrap(), responses)
}

fn server_with_listener(
    listener: TcpListener,
    responses: Vec<(u16, String)>,
) -> (String, thread::JoinHandle<Vec<Request>>) {
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        let mut requests = vec![];
        for (status, body) in responses {
            let start = Instant::now();
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(s) => break s,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(10) =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("fake HTTP accept failed: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = String::new();
            let mut length = 0;
            loop {
                let mut header = String::new();
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse::<usize>().unwrap();
                }
                headers.push_str(&header);
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).unwrap();
            requests.push(Request {
                line,
                headers,
                body: String::from_utf8(bytes).unwrap(),
            });
            let kind = if body.starts_with("data: ") {
                "text/event-stream"
            } else {
                "application/json"
            };
            write!(stream, "HTTP/1.1 {status} Test\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        requests
    });
    (base, handle)
}

fn account(dir: &tempfile::TempDir, fresh: bool) {
    let expires = if fresh {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600
    } else {
        1
    };
    let data = json!({"chatgpt":{"active":0,"accounts":[{"label":"test","email":"test@example.test","sub":"subject","client_id":"issued","access_token":"fake-access","refresh_token":"fake-refresh","id_token":"fake-id","scopes":["chatgpt.tokens.use.direct"],"expires_at":expires}]}});
    fs::write(dir.path().join("auth.json"), data.to_string()).unwrap();
}

fn auth_file(dir: &tempfile::TempDir) -> Value {
    serde_json::from_slice(&fs::read(dir.path().join("auth.json")).unwrap()).unwrap()
}

fn run(dir: &tempfile::TempDir, base: &str, args: &[&str]) -> Output {
    {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", dir.path())
    .env("HARN_TEST_LOOPBACK", "1")
    .env("HARN_TEST_OPENAI_ORIGIN", base)
    .env("HARN_OPENAI_AUTH_BASE", "http://127.0.0.1:1")
    .env("OPENAI_BASE_URL", "http://127.0.0.1:1/v1")
    .args(args)
    .stdin(Stdio::null())
    .output()
    .unwrap()
}

fn response_token() -> String {
    json!({"access_token":"new-access","refresh_token":"new-refresh","expires_in":3600,"scope":"chatgpt.tokens.use.direct"}).to_string()
}

#[test]
fn refresh_rotation_models_and_terminal_error() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, false);
    let catalog = json!({"models":[{"slug":"visible","display_name":"Visible Model","visibility":"list"},{"slug":"hidden","display_name":"Hidden","visibility":"hidden"}]}).to_string();
    let (base, handle) = server(vec![(200, response_token()), (200, catalog)]);
    let out = run(
        &dir,
        &base,
        &["models", "chatgpt", "--account", "test@example.test"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "visible  Visible Model\n"
    );
    let requests = handle.join().unwrap();
    assert!(
        requests[0]
            .line
            .starts_with("POST /api/accounts/oauth/token ")
    );
    assert!(requests[0].body.contains("grant_type=refresh_token"));
    assert!(requests[0].body.contains("client_id=issued"));
    assert!(requests[0].body.contains("refresh_token=fake-refresh"));
    assert!(!requests[0].body.contains("scope="));
    assert!(
        requests[1]
            .headers
            .to_lowercase()
            .contains("authorization: bearer new-access")
    );
    let data = auth_file(&dir);
    let a = &data["chatgpt"]["accounts"][0];
    assert!(a["refresh_token"] == "new-refresh" && a["access_token"] == "new-access");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(dir.path().join("auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let mut data = data;
    data["chatgpt"]["accounts"][0]["expires_at"] = json!(1);
    fs::write(dir.path().join("auth.json"), data.to_string()).unwrap();
    let (base, handle) = server(vec![(
        400,
        json!({"error":"refresh_token_reused"}).to_string(),
    )]);
    let out = run(&dir, &base, &["models", "chatgpt"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("harn login chatgpt"));
    assert!(
        handle.join().unwrap()[0]
            .body
            .contains("refresh_token=new-refresh")
    );
    let data = auth_file(&dir);
    let a = &data["chatgpt"]["accounts"][0];
    assert!(a["refresh_token"] == "" && a["access_token"] == "" && a["id_token"] == "");
    assert_eq!(a["client_id"], "issued");
}

#[test]
fn a_failed_early_refresh_keeps_the_valid_token() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, false);
    let mut data = auth_file(&dir);
    let soon = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() + 120;
    data["chatgpt"]["accounts"][0]["access_token"] = json!("still-valid");
    data["chatgpt"]["accounts"][0]["expires_at"] = json!(soon);
    fs::write(dir.path().join("auth.json"), data.to_string()).unwrap();
    let (base, handle) = server(vec![
        (503, "{}".into()),
        (200, json!({"models":[]}).to_string()),
    ]);
    let out = run(&dir, &base, &["models", "chatgpt"]);
    assert!(out.status.success(), "{out:?}");
    let headers = handle.join().unwrap()[1].headers.to_lowercase();
    assert!(headers.contains("authorization: bearer still-valid"));
}

#[test]
fn unreachable_signing_keys_keep_the_rotated_refresh_token() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, false);
    // Header {"alg":"RS256","kid":"x"}; the key fetch fails once the server stops.
    let id = "eyJhbGciOiJSUzI1NiIsImtpZCI6IngifQ.e30.c2ln";
    let token = json!({"access_token":"new-access","refresh_token":"new-refresh","expires_in":3600,"id_token":id}).to_string();
    let (base, handle) = server(vec![(200, token)]);
    let out = run(&dir, &base, &["models", "chatgpt"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("could not retrieve OpenID signing keys")
    );
    handle.join().unwrap();
    let data = auth_file(&dir);
    let a = &data["chatgpt"]["accounts"][0];
    assert!(a["refresh_token"] == "new-refresh" && a["access_token"] == "");
}

#[test]
fn plan_payload_and_unauthorized_retry() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    fs::write(
        dir.path().join("config.json"),
        json!({"pricing":{"models":{
            "openai/test":{"input":2,"output":10,"cache_read":0.1}
        }}})
        .to_string(),
    )
    .unwrap();
    let stream = [
        json!({"type":"response.output_text.delta","output_index":0,"delta":"hello"}),
        json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":2,"input_tokens_details":{"cached_tokens":20}}}}),
    ].iter().map(|v| format!("data: {v}\n\n")).collect::<String>();
    let (base, handle) = server(vec![
        (401, "{}".into()),
        (200, response_token()),
        (200, stream),
    ]);
    let out = run(&dir, &base, &["-m", "chatgpt/test", "hello"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains(" · plan"));
    let meter = String::from_utf8_lossy(&out.stderr);
    assert!(
        meter.contains("cache 20.0%") && meter.contains("≈$0.0002 api-equiv"),
        "{meter}"
    );
    let requests = handle.join().unwrap();
    assert!(
        requests[0]
            .headers
            .to_lowercase()
            .contains("authorization: bearer fake-access")
    );
    assert!(
        requests[2]
            .headers
            .to_lowercase()
            .contains("authorization: bearer new-access")
    );
    assert_eq!(requests[0].body, requests[2].body);
    let body: Value = serde_json::from_str(&requests[0].body).unwrap();
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    for key in [
        "background",
        "conversation",
        "max_output_tokens",
        "max_tool_calls",
        "metadata",
        "moderation",
        "multi_agent",
        "prompt",
        "prompt_cache_retention",
        "safety_identifier",
        "temperature",
        "top_logprobs",
        "top_p",
        "truncation",
        "user",
        "previous_response_id",
    ] {
        assert!(body.get(key).is_none(), "unsupported field {key}");
    }
    assert_eq!(body["tools"][0]["type"], "namespace");
    assert_eq!(body["tools"][0]["name"], "harn");
    assert_eq!(body["tools"][0]["tools"].as_array().unwrap().len(), 4);
    assert_eq!(body["tools"][0]["tools"][0]["type"], "function");
    assert_eq!(body["input"][0]["role"], "developer");
    assert_eq!(body["input"][1]["role"], "user");
    assert!(body.get("instructions").is_none());
    assert_eq!(body["parallel_tool_calls"], true);
    let id = body["prompt_cache_key"].as_str().unwrap();
    for req in [&requests[0], &requests[2]] {
        for name in ["session-id", "thread-id", "x-client-request-id"] {
            assert!(
                req.headers
                    .lines()
                    .any(|line| line == format!("{name}: {id}"))
            );
        }
    }
}

#[test]
fn no_session_allocates_a_new_cache_key_each_run() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    let response = (
        200,
        "data: {\"type\":\"response.completed\",\"response\":{}}\n\n".to_string(),
    );
    let (base, server) = server(vec![response.clone(), response]);
    for _ in 0..2 {
        assert!(
            run(&dir, &base, &["--no-session", "-m", "chatgpt/test", "same"])
                .status
                .success()
        );
    }
    let keys: Vec<String> = server
        .join()
        .unwrap()
        .iter()
        .map(|r| {
            let body: Value = serde_json::from_str(&r.body).unwrap();
            body["prompt_cache_key"].as_str().unwrap().to_owned()
        })
        .collect();
    assert!(keys.iter().all(|k| !k.is_empty()));
    assert_ne!(keys[0], keys[1]);
}

#[test]
fn replay_phases_survive_plan_continue() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    let reply = |text| {
        let event = json!({"type": "response.completed", "response": {"output": [{
            "type": "message", "role": "assistant", "phase": "final_answer",
            "content": [{"type": "output_text", "text": text}]
        }]}});
        (200, format!("data: {event}\n\n"))
    };
    let (base, handle) = server(vec![reply("noted."), reply("continued.")]);
    let first = run(&dir, &base, &["-m", "chatgpt/test", "remember this"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = run(&dir, &base, &["--continue", "go on"]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&resumed.stdout), "continued.\n");

    let requests = handle.join().unwrap();
    let second: Value = serde_json::from_str(&requests[1].body).unwrap();
    let first: Value = serde_json::from_str(&requests[0].body).unwrap();
    assert_eq!(first["prompt_cache_key"], second["prompt_cache_key"]);
    assert_eq!(first["input"][0], second["input"][0]);
    assert_eq!(
        json!(second["input"].as_array().unwrap()[1..]),
        json!([
            {"type":"message","role":"user","content":"remember this"},
            {"type":"message","role":"assistant","content":"noted.","phase":"final_answer"},
            {"type":"message","role":"user","content":"go on"}
        ])
    );
}

#[test]
fn logout_revokes_selected_registration() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    // Bind a discovery server first so the advertised endpoint has the actual origin.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (base, handle) = server_with_listener(
        listener,
        vec![
            (
                200,
                json!({"revocation_endpoint":format!("{base}/revoke")}).to_string(),
            ),
            (200, String::new()),
        ],
    );
    let out = run(
        &dir,
        &base,
        &["logout", "chatgpt", "--account", "test@example.test"],
    );
    assert!(out.status.success());
    let requests = handle.join().unwrap();
    assert!(
        requests[0]
            .line
            .starts_with("GET /.well-known/openid-configuration ")
    );
    assert!(requests[1].line.starts_with("POST /revoke "));
    assert!(requests[1].body.contains("token=fake-refresh"));
    assert!(requests[1].body.contains("token_type_hint=refresh_token"));
    assert!(requests[1].body.contains("client_id=issued"));
    let account = &auth_file(&dir)["chatgpt"]["accounts"][0];
    assert!(
        account["refresh_token"] == ""
            && account["access_token"] == ""
            && account["id_token"] == ""
    );
    assert_eq!(account["client_id"], "issued");
}

#[test]
fn plan_namespaced_tool_history() {
    let dir = tempfile::tempdir().unwrap();
    account(&dir, true);
    let first = [
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","summary":[],"encrypted_content":"opaque"}}),
        json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","namespace":"harn","name":"read","call_id":"call_1","arguments":""}}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"path\":\"sample.txt\"}"}),
        json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":2}}}),
    ].iter().map(|v| format!("data: {v}\n\n")).collect::<String>();
    let final_stream = [
        json!({"type":"response.output_text.delta","output_index":0,"delta":"done"}),
        json!({"type":"response.completed","response":{}}),
    ]
    .iter()
    .map(|v| format!("data: {v}\n\n"))
    .collect::<String>();
    fs::write(dir.path().join("sample.txt"), "sample text").unwrap();
    let (base, handle) = server(vec![(200, first), (200, final_stream)]);
    let out = run(
        &dir,
        &base,
        &[
            "-m",
            "chatgpt/test",
            "--reasoning",
            "high",
            "--cwd",
            dir.path().to_str().unwrap(),
            "read the sample",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let requests = handle.join().unwrap();
    let first: Value = serde_json::from_str(&requests[0].body).unwrap();
    let second: Value = serde_json::from_str(&requests[1].body).unwrap();
    assert_eq!(first["prompt_cache_key"], second["prompt_cache_key"]);
    assert_eq!(
        first["reasoning"],
        json!({"effort":"high","summary":"auto"})
    );
    assert_eq!(second["reasoning"], first["reasoning"]);
    let previous = first["input"].as_array().unwrap();
    assert_eq!(
        second["input"].as_array().unwrap()[..previous.len()],
        previous[..]
    );
    assert_eq!(first["tools"], second["tools"]);
    let input = &second["input"].as_array().unwrap()[1..];
    assert_eq!(input[1]["encrypted_content"], "opaque");
    assert_eq!(input[2]["namespace"], "harn");
    assert_eq!(input[2]["call_id"], "call_1");
    assert_eq!(input[3]["type"], "function_call_output");
    assert_eq!(input[3]["namespace"], "harn");
    assert_eq!(input[3]["call_id"], "call_1");
    assert!(input[3]["output"].as_str().unwrap().contains("sample text"));
}

#[path = "support/oidc.rs"]
mod oidc;

#[path = "support/provider_diagnostics.rs"]
mod provider_diagnostics;
