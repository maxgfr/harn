use serde_json::{Value, json};
use std::io::Write;

#[path = "support/sse.rs"]
mod mock;
use mock::server;

fn text_response(text: &str) -> Vec<Value> {
    vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}),
        json!({"type":"message_stop"}),
    ]
}

fn cli(dir: &tempfile::TempDir, url: &str) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_harn"));
    command
        .env("HARN_HOME", dir.path().join("harn"))
        .env("ANTHROPIC_BASE_URL", url)
        .env("ANTHROPIC_API_KEY", "fixture-key")
        .env("HARN_MODEL", "anthropic/test")
        .env_remove("HARN_FORCE_REPL")
        .env_remove("HARN_REASONING")
        .current_dir(dir.path())
        .stdin(std::process::Stdio::null());
    command
}

fn json_events(output: std::process::Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        lines
            .iter()
            .all(|line| line.get("type").is_some() && line.get("data").is_some())
    );
    assert_eq!(lines.last().unwrap()["type"], "result");
    assert_eq!(lines.last().unwrap()["data"]["is_error"], false);
    lines
}

#[test]
fn json_continue_and_resume_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        text_response("first answer"),
        text_response("second answer"),
        text_response("third answer"),
    ]);
    let first = json_events(
        cli(&dir, &url)
            .args(["--json", "first prompt"])
            .output()
            .unwrap(),
    );
    let result = &first.last().unwrap()["data"];
    assert_eq!(result["text"], "first answer");
    assert_eq!(result["usage"]["input"], 100);
    assert_eq!(result["usage"]["output"], 2);
    let id = result["session"].as_str().unwrap();
    assert_eq!(id.len(), 8);
    let second = json_events(
        cli(&dir, &url)
            .args(["--json", "--continue", "second prompt"])
            .output()
            .unwrap(),
    );
    assert_eq!(second.last().unwrap()["data"]["session"], id);
    let third = json_events(
        cli(&dir, &url)
            .args(["--json", "--resume", &id[..5], "third prompt"])
            .output()
            .unwrap(),
    );
    assert_eq!(third.last().unwrap()["data"]["session"], id);
    let requests = handle.join().unwrap();
    assert_eq!(
        requests[1]["messages"][0]["content"][0]["text"],
        "first prompt"
    );
    assert_eq!(
        requests[1]["messages"][1]["content"][0]["text"],
        "first answer"
    );
    assert_eq!(
        requests[1]["messages"][2]["content"][0]["text"],
        "second prompt"
    );
    assert_eq!(
        requests[2]["messages"][3]["content"][0]["text"],
        "second answer"
    );
    let output = cli(&dir, &url).arg("sessions").output().unwrap();
    assert!(output.status.success());
    let list = String::from_utf8(output.stdout).unwrap();
    assert!(list.contains(id) && list.contains("anthropic/test") && list.contains("first prompt"));
}

#[test]
fn repl_compaction_alias_and_no_session() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        text_response("answer"),
        text_response("handoff"),
        text_response("after"),
    ]);
    std::fs::create_dir(dir.path().join("harn")).unwrap();
    std::fs::write(
        dir.path().join("harn/config.json"),
        r#"{"aliases":{"other":"anthropic/other"},"default_model":"anthropic/ignored"}"#,
    )
    .unwrap();
    let mut child = cli(&dir, &url)
        .args(["--repl", "--no-session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"/help\nfirst \\\nline\n/compact focus\n/model other\nnext\n/quit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "answer\nhandoff\nafter\n"
    );
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("/compact")
    );
    assert!(!dir.path().join("harn/sessions").exists());
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["model"], "test");
    assert_eq!(
        requests[0]["messages"][0]["content"][0]["text"],
        "first \nline"
    );
    assert!(requests[1].get("tools").is_none());
    assert!(
        requests[1]["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("focus")
    );
    assert_eq!(requests[2]["model"], "other");
    assert_eq!(
        requests[2]["messages"][0]["content"][0]["text"],
        "[harn] Summary of earlier conversation:\nhandoff"
    );
}

#[test]
fn retry_after_partial_output_persists_only_success() {
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        vec![
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"discarded"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"abandoned","name":"write","input":{"path":"never","content":"test"}}}),
            json!({"type":"error","error":{"type":"overloaded_error"}}),
        ],
        text_response("accepted"),
    ]);
    let output = cli(&dir, &url).args(["--json", "hello"]).output().unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("[harn] retrying…"));
    let events = json_events(output);
    assert_eq!(events.iter().filter(|e| e["type"] == "retry").count(), 1);
    assert_eq!(events.last().unwrap()["data"]["text"], "accepted");
    assert!(!dir.path().join("never").exists());
    let root = dir.path().join("harn/sessions");
    let folder = std::fs::read_dir(root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let path = std::fs::read_dir(folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let transcript = std::fs::read_to_string(path).unwrap();
    assert!(!transcript.contains("discarded") && !transcript.contains("abandoned"));
    assert_eq!(transcript.matches("accepted").count(), 1);
    let requests = handle.join().unwrap();
    assert_eq!(requests[0], requests[1]);
}

#[test]
fn reasoning_precedence_and_repl_updates() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("ok"); 8]);
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    let config = home.join("config.json");
    let run = |env: Option<&str>, level: Option<&str>| {
        let mut cmd = cli(&dir, &url);
        cmd.env("HARN_MODEL", "anthropic/claude-haiku-4-5");
        if let Some(env) = env {
            cmd.env("HARN_REASONING", env);
        }
        if let Some(level) = level {
            cmd.args(["--reasoning", level]);
        }
        json_events(
            cmd.args(["--json", "--no-session", "hello"])
                .output()
                .unwrap(),
        );
    };
    run(None, None);
    std::fs::write(&config, r#"{"reasoning":"low"}"#).unwrap();
    run(None, None);
    run(Some("medium"), None);
    run(Some("medium"), Some("xhigh"));
    let mut child = cli(&dir, &url)
        .env("HARN_MODEL", "anthropic/claude-haiku-4-5")
        .args(["--repl", "--no-session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(
        b"/reasoning high\nfirst\n/reasoning medium\n/compact\n/reasoning invalid\nsecond\n/model anthropic/other\n/reasoning none\n/new\nthird\n/quit\n",
    ).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("reasoning must be one of"));
    let requests = handle.join().unwrap();
    let budgets = [
        None,
        Some(2048),
        Some(8191),
        Some(8191),
        Some(8191),
        Some(8191),
        Some(8191),
        None,
    ];
    for (request, budget) in requests.iter().zip(budgets) {
        if let Some(budget) = budget {
            assert_eq!(
                request["thinking"],
                json!({"type":"enabled","budget_tokens":budget})
            );
            assert_eq!(request["max_tokens"], 8192);
        } else {
            assert!(request.get("thinking").is_none());
            assert_eq!(request["max_tokens"], 8192);
        }
    }
    assert_eq!(requests[7]["model"], "other");
}

#[test]
fn streamed_text_precedes_status_with_exactly_one_newline() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("ok"), text_response("ok\n")]);
    let path = dir.path().join("combined.txt");
    for _ in 0..2 {
        let file = std::fs::File::create(&path).unwrap();
        let status = cli(&dir, &url)
            .args(["--no-session", "hello"])
            .stdout(Stdio::from(file.try_clone().unwrap()))
            .stderr(Stdio::from(file))
            .status()
            .unwrap();
        assert!(status.success());
        let combined = std::fs::read_to_string(&path).unwrap();
        assert!(combined.starts_with("ok\nturn 1 ·"), "{combined:?}");
        assert_eq!(combined.lines().count(), 2);
    }
    handle.join().unwrap();
}

#[test]
fn broken_output_cancels_before_a_tool_and_artifact_is_absent() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = server(vec![vec![
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call","name":"write","input":{"path":"output","content":"unexpected"}}}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ]]);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = cli(&dir, &url)
        .args(["--no-session", "--json", "prompt"])
        .stdout(writer)
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(!dir.path().join("output").exists());
    server.join().unwrap();
}

#[test]
fn bounded_continuations_return_all_text_in_quiet_and_json() {
    for mode in ["--quiet", "--json"] {
        let dir = tempfile::tempdir().unwrap();
        let frames = ["first", " second", " third"]
            .into_iter()
            .map(|text| {
                let mut frames = text_response(text);
                frames[4]["delta"]["stop_reason"] = json!("max_tokens");
                frames
            })
            .collect();
        let (url, server) = server(frames);
        let out = cli(&dir, &url).args([mode, "prompt"]).output().unwrap();
        assert!(!out.status.success());
        let stdout = String::from_utf8(out.stdout).unwrap();
        if mode == "--json" {
            let last: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
            assert_eq!(last["data"]["text"], "first second third");
            assert_eq!(last["data"]["is_error"], true);
        } else {
            assert_eq!(stdout, "first second third\n");
        }
        server.join().unwrap();
    }
}

#[test]
fn eager_tool_input_requires_a_valid_json_object() {
    for arguments in ["[1]", "{"] {
        let calls = vec![
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","name":"write","id":"call","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":arguments}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ];
        let dir = tempfile::tempdir().unwrap();
        let (url, server) = server(vec![calls, text_response("recovered")]);
        let output = cli(&dir, &url)
            .args(["--no-session", "--json", "write"])
            .output()
            .unwrap();
        let events = json_events(output);
        assert!(events.iter().any(|e| {
            e["type"] == "tool_end"
                && e["data"]["is_error"] == true
                && e["data"]["output"]
                    .as_str()
                    .unwrap()
                    .contains("expected an object")
        }));
        let requests = server.join().unwrap();
        assert_eq!(requests[1]["messages"][2]["content"][0]["is_error"], true);
    }
}
