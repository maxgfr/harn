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
    let mut command = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    };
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "answer\nafter\n");
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("[harn] compacted 2 messages into a 2-token summary")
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
    assert!(String::from_utf8_lossy(&output.stderr).contains("[harn] retrying ("));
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
        Some(8192),
        Some(31999),
        Some(24576),
        Some(8192),
        Some(8192),
        None,
    ];
    for (request, budget) in requests.iter().zip(budgets) {
        if let Some(budget) = budget {
            assert_eq!(
                request["thinking"],
                json!({"type":"enabled","budget_tokens":budget})
            );
        } else {
            assert!(request.get("thinking").is_none());
        }
        assert_eq!(
            request["max_tokens"],
            if request["model"] == "other" {
                8192
            } else {
                32000
            }
        );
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

#[test]
fn output_limit_setting_and_recovery_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let truncated = vec![
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"partial","name":"write","input":{}}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}),
        json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
        json!({"type":"message_stop"}),
    ];
    let (url, server) = server(vec![
        text_response("ok"),
        truncated,
        text_response("recovered"),
    ]);
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"max_tokens":1500}"#).unwrap();
    for extra in [vec![], vec!["--max-tokens", "700"]] {
        let out = cli(&dir, &url)
            .args(extra)
            .args(["--no-session", "--quiet", "hello"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let requests = server.join().unwrap();
    assert_eq!(requests[0]["max_tokens"], 1500);
    assert_eq!(requests[1]["max_tokens"], 700);
    let result = &requests[2]["messages"][2]["content"][0];
    assert_eq!(result["tool_use_id"], "partial");
    assert_eq!(result["is_error"], true);
    assert!(
        result["content"]
            .as_str()
            .unwrap()
            .contains("max_tokens=700")
    );
}

#[test]
fn interrupted_stream_names_the_io_error_on_retry() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = server(vec![
        vec![
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"partial"}}),
        ],
        text_response("complete"),
    ]);
    let out = cli(&dir, &url)
        .args(["--no-session", "--quiet", "hello"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(&format!(
        "[harn] retrying ({})…",
        std::io::ErrorKind::UnexpectedEof
    )));
    assert_eq!(out.stdout, b"complete\n");
    server.join().unwrap();
}

#[test]
fn sandbox_config_env_and_cli_reach_prompt_and_shell() {
    let dir = tempfile::tempdir_in(harn::config::home_dir().unwrap()).unwrap();
    let work = dir.path().join("work");
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&work).unwrap();
    let call = vec![
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"probe","name":"bash","input":{"command":"touch \"$HOME/harn-sandbox-probe\""}}}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ];
    let (url, server) = server(
        (0..4)
            .flat_map(|_| [call.clone(), text_response("ok")])
            .collect(),
    );
    for (config, env, flags, expected) in [
        (
            r#"{"sandbox":"workspace","network":false}"#,
            None,
            vec![],
            Some("off"),
        ),
        ("{}", Some("workspace"), vec![], Some("on")),
        (
            "{}",
            Some("off"),
            vec!["--sandbox", "--no-network"],
            Some("off"),
        ),
        ("{}", None, vec![], None),
    ] {
        std::fs::write(home.join("config.json"), config).unwrap();
        let mut cmd = cli(&dir, &url);
        cmd.env_remove("HARN_SANDBOX")
            .env("HOME", dir.path())
            .current_dir(&work);
        if let Some(mode) = env {
            cmd.env("HARN_SANDBOX", mode);
        }
        let output = cmd
            .args(flags)
            .args(["--json", "--no-session", "probe"])
            .output()
            .unwrap();
        let events = json_events(output);
        let result = events.iter().find(|e| e["type"] == "tool_end").unwrap();
        assert_eq!(result["data"]["is_error"], expected.is_some());
        assert_eq!(
            dir.path().join("harn-sandbox-probe").exists(),
            expected.is_none()
        );
    }
    for (request, expected) in
        server
            .join()
            .unwrap()
            .iter()
            .step_by(2)
            .zip([Some("off"), Some("on"), Some("off"), None])
    {
        let prompt = request["system"][0]["text"].as_str().unwrap();
        let environment = prompt
            .split("<environment>")
            .nth(1)
            .unwrap()
            .split("</environment>")
            .next()
            .unwrap();
        assert_eq!(
            environment.contains("Shell commands run in a sandbox"),
            expected.is_some()
        );
        if let Some(network) = expected {
            assert!(environment.contains(&format!("network is {network}.")));
        }
    }
}

#[test]
fn unavailable_policy_is_fatal_unless_best_effort_is_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = server(vec![text_response("ok")]);
    let run = |flag| {
        cli(&dir, &url)
            .env("TMPDIR", dir.path().join("unavailable-temp-root"))
            .args([flag, "--no-session", "--json", "hello"])
            .output()
            .unwrap()
    };
    let strict = run("--sandbox");
    assert!(!strict.status.success());
    assert!(String::from_utf8_lossy(&strict.stderr).contains("cannot enable workspace sandbox"));
    let fallback = run("--sandbox=best-effort");
    assert!(String::from_utf8_lossy(&fallback.stderr).contains("without confinement"));
    assert_eq!(json_events(fallback).last().unwrap()["data"]["text"], "ok");
    let requests = server.join().unwrap();
    assert!(
        !requests[0]["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Shell commands run in a sandbox:")
    );
}

#[test]
fn first_delta_reaches_stdout_before_completion_and_next_turn_reuses_socket() {
    use std::{io::Read, net::TcpListener, process::Stdio, sync::mpsc, thread, time::Duration};

    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (observed, ack) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        mock::read_request(&mut stream);
        let early = format!(
            "data: {}\n\n",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"early"}})
        );
        let tail = [
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"c","name":"read","input":{"path":"sample"}}}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ].iter().map(|v| format!("data: {v}\n\n")).collect::<String>();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{early}",early.len()+tail.len()).unwrap();
        stream.flush().unwrap();
        ack.recv_timeout(Duration::from_secs(5)).unwrap();
        stream.write_all(tail.as_bytes()).unwrap();
        let second = mock::read_request(&mut stream);
        assert_eq!(second["messages"][2]["content"][0]["type"], "tool_result");
        let body = text_response("done")
            .iter()
            .map(|v| format!("data: {v}\n\n"))
            .collect::<String>();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    });
    let mut child = cli(&dir, &url)
        .args(["--no-session", "hello"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut prefix = [0; 5];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut prefix)
        .unwrap();
    assert_eq!(&prefix, b"early");
    observed.send(()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    server.join().unwrap();
}

#[test]
fn debug_dump_redacts_credentials_and_keeps_model_request_intact() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("dumps");
    let (url, server) = server(vec![text_response("done"), text_response("done")]);
    let prompt = "Check sk-test-synthetic and fixture-key in the tool results.";
    for _ in 0..2 {
        let output = cli(&dir, &url)
            .env("HARN_DEBUG_REQUESTS", &dest)
            .args(["--no-session", prompt])
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    for body in server.join().unwrap() {
        assert_eq!(body["messages"][0]["content"][0]["text"], prompt);
    }
    let files: Vec<_> = std::fs::read_dir(dest)
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(files.len(), 2);
    for f in files {
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let raw = std::fs::read_to_string(f.path()).unwrap();
        assert!(!raw.contains("sk-test-synthetic") && !raw.contains("fixture-key"));
        let dump: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            dump["headers"],
            json!(["accept", "anthropic-version", "content-type", "x-api-key"])
        );
        assert_eq!(
            dump["body"]["messages"][0]["content"][0]["text"],
            "Check [redacted] and [redacted] in the tool results."
        );
    }
}

#[test]
fn frozen_prefix_survives_compaction_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = server(
        (0..5)
            .map(|i| text_response(&format!("answer{i}")))
            .collect(),
    );
    let instructions = dir.path().join("AGENTS.md");
    std::fs::write(&instructions, "original project instructions").unwrap();
    let first = json_events(cli(&dir, &url).args(["--json", "hi"]).output().unwrap());
    let id = first.last().unwrap()["data"]["session"].as_str().unwrap();
    std::fs::write(instructions, "modified instructions").unwrap();
    let mut child = cli(&dir, &url)
        .args(["--resume", id, "--repl"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"second\n/compact\nthird\nfourth\n/quit\n")
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    let bodies = server.join().unwrap();
    let sys = bodies[0]["system"][0]["text"].as_str().unwrap();
    assert!(sys.find("<skills>").unwrap() < sys.find("original project instructions").unwrap());
    assert!(
        sys.find("original project instructions").unwrap() < sys.find("<environment>").unwrap()
    );
    for i in [1, 3, 4] {
        assert_eq!(bodies[0]["system"], bodies[i]["system"]);
        assert_eq!(bodies[0]["tools"], bodies[i]["tools"]);
    }
    assert_eq!(bodies[3]["messages"][0], bodies[4]["messages"][0]);
    assert!(
        bodies[3]["messages"][0]
            .to_string()
            .contains("Summary of earlier conversation")
    );
    assert!(!bodies[3]["messages"].to_string().contains("answer0"));
    let report = cli(&dir, &url)
        .env("HARN_OFFLINE", "1")
        .args(["usage", "session", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&report.stdout).unwrap()[0]["turns"],
        5
    );
}

#[test]
fn hourly_cache_control_and_estimated_turn_session_and_result_cost() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    let config = json!({"anthropic":{"cache_ttl":"1h"}, "pricing":{"fetch":false,"models":{"anthropic/test":{"input":2,"output":10,"cache_read":0.1,"cache_write":2.5}}}});
    std::fs::write(home.join("config.json"), config.to_string()).unwrap();
    let (url, server) = server(vec![text_response("ok"), text_response("again")]);
    for (i, args) in [vec!["--json", "hi"], vec!["--json", "-c", "again"]]
        .iter()
        .enumerate()
    {
        let events = json_events(cli(&dir, &url).args(args).output().unwrap());
        for event in events
            .iter()
            .filter(|e| e["type"] == "turn_end" || e["type"] == "result")
        {
            assert_eq!(event["data"]["cost_usd"], 0.00022);
            assert_eq!(event["data"]["cost_source"], "override");
            assert_eq!(event["data"]["session_cost_usd"], 0.00022 * (i + 1) as f64);
        }
    }
    for body in server.join().unwrap() {
        for part in [
            &body["system"][0],
            body["tools"].as_array().unwrap().last().unwrap(),
            &body["messages"].as_array().unwrap().last().unwrap()["content"][0],
        ] {
            assert_eq!(
                part["cache_control"],
                json!({"type":"ephemeral","ttl":"1h"})
            );
        }
    }
    assert!(!home.join("prices.lock").exists());
}

#[test]
fn budget_answers_whole_tool_batch_and_blocks_resume_before_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join("config.json"),json!({"max_cost_usd":1.0,"pricing":{"models":{"anthropic/test":{"input":10000,"output":0}}}}).to_string()).unwrap();
    let (url, server) = server(vec![vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":100}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"a","name":"write","input":{"path":"skip","content":"skip"}}}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"b","name":"read","input":{"path":"skip"}}}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ]]);
    for args in [
        vec!["--max-cost", "0.5", "--json", "hello"],
        vec!["--continue", "again"],
    ] {
        let out = cli(&dir, &url).args(args).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("reached --max-cost"));
    }
    assert_eq!(server.join().unwrap().len(), 1);
    assert!(!dir.path().join("skip").exists());
    let folder = std::fs::read_dir(home.join("sessions"))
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
    let saved = std::fs::read_to_string(path).unwrap();
    let last: Value = serde_json::from_str(saved.lines().last().unwrap()).unwrap();
    assert_eq!(last["message"]["content"].as_array().unwrap().len(), 2);
    for b in last["message"]["content"].as_array().unwrap() {
        assert_eq!(b["type"], "tool_result");
        assert_eq!(b["is_error"], true);
    }
}

#[test]
fn one_shot_cache_share_and_cost_cover_each_model_response() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        json!({"pricing":{"models":{"anthropic/test":{"input":2,"output":10,"cache_read":0.1}}}})
            .to_string(),
    )
    .unwrap();
    let mut first = text_response("one");
    first[0]["message"]["usage"] = json!({"input_tokens":10,"cache_read_input_tokens":90});
    first[4]["delta"]["stop_reason"] = json!("max_tokens");
    let (url, server) = server(vec![first, text_response("two")]);
    let events = json_events(cli(&dir, &url).args(["--json", "hi"]).output().unwrap());
    let last = events.iter().rfind(|e| e["type"] == "turn_end").unwrap();
    assert!(
        last["data"]["status"]
            .as_str()
            .unwrap()
            .contains("cache 45.0%")
    );
    assert_eq!(last["data"]["cost_usd"], 0.00022);
    let result = &events.last().unwrap()["data"];
    assert_eq!(result["cost_source"], "override");
    assert!((result["cost_usd"].as_f64().unwrap() - 0.000269).abs() < 1e-12);
    assert_eq!(result["session_cost_usd"], result["cost_usd"]);
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn sessions_rename_search_export_resume_and_remove() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("done")]);
    let events = json_events(
        cli(&dir, &url)
            .args(["--json", "fix the parser"])
            .output()
            .unwrap(),
    );
    handle.join().unwrap();
    let id = events.last().unwrap()["data"]["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let repl = |input: &str, args: &[&str]| {
        let mut child = cli(&dir, &url)
            .arg("--repl")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let (ok, err) = repl(
        "/rename  Parser   work\n/export\n/sessions parser\n",
        &["-r", &id],
    );
    assert!(ok && err.contains("Renamed conversation"), "{err}");
    assert!(
        err.contains(&format!("{id}  ")) && err.contains("Parser work"),
        "{err}"
    );
    let exported = std::fs::read_to_string(dir.path().join(format!("harn-{id}.md"))).unwrap();
    assert!(exported.starts_with("# Parser work\n"), "{exported}");
    assert!(exported.contains("## User\n\nfix the parser\n\n## Assistant\n\ndone\n"));

    // The picker never offers the active conversation, so the second /resume fails.
    let (ok, err) = repl("/resume\n1\n/resume\n1\n", &[]);
    assert!(
        !ok && err.contains("  1. 20") && err.contains("Parser work"),
        "{err}"
    );
    assert!(err.contains(&format!("Resumed {id} (2 messages")), "{err}");
    assert!(err.contains("no other conversations"), "{err}");
    assert!(err.contains("tools mode"), "{err}");

    let list = |args: &[&str]| {
        let output = cli(&dir, &url).arg("sessions").args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let found: Value =
        serde_json::from_str(list(&["--search", "PARSER", "--json"]).trim()).unwrap();
    assert_eq!(found["id"], id.as_str());
    assert_eq!(found["title"], "Parser work");
    assert_eq!(found["first_prompt"], "fix the parser");
    assert!(list(&["--search", "nothing"]).is_empty());
    let output = cli(&dir, &url)
        .args(["sessions", "rm", &id[..8]])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(list(&[]).is_empty());
}

#[test]
fn piped_text_is_a_prompt_and_never_a_host_command() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("one"), text_response("two")]);
    let run = |args: &[&str], input: &str| {
        let mut child = cli(&dir, &url)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        child.wait_with_output().unwrap()
    };
    let report = dir.path().join("report.md");
    std::fs::write(&report, "mine\n").unwrap();
    json_events(run(&["--json", "private question"], ""));
    // The whole pipe reaches the model, and nothing happens on the host.
    json_events(run(&["-c", "--json"], "/export report.md\n"));
    let requests = handle.join().unwrap();
    assert!(requests[1].to_string().contains("/export report.md"));
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "mine\n");
    // A pipe cannot complete a command given on the command line either.
    let out = run(&["-c", "/export"], "report.md\n");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("/export takes no piped text"),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "mine\n");
    // Commands on the command line still run.
    assert!(run(&["-c", "/export report.md"], "").status.success());
    assert!(
        std::fs::read_to_string(&report)
            .unwrap()
            .contains("private question")
    );
}

#[test]
fn no_session_never_writes_to_a_saved_conversation() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("saved"), text_response("private")]);
    let events = json_events(cli(&dir, &url).args(["--json", "hello"]).output().unwrap());
    let id = events.last().unwrap()["data"]["session"].as_str().unwrap();
    let saved = || {
        let mut files = Vec::new();
        for project in std::fs::read_dir(dir.path().join("harn/sessions")).unwrap() {
            for file in std::fs::read_dir(project.unwrap().path()).unwrap() {
                let path = file.unwrap().path();
                files.push((path.clone(), std::fs::read_to_string(path).unwrap()));
            }
        }
        files
    };
    let before = saved();
    assert_eq!(before.len(), 1);
    let mut child = cli(&dir, &url)
        .args(["--no-session", "--repl"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!("/resume {id}\n/resume\n/new\n/rename x\nprivate words\n/export\n");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        err.matches("--no-session conflicts with /resume").count(),
        2,
        "{err}"
    );
    assert!(!out.status.success());
    assert!(
        handle.join().unwrap()[1]
            .to_string()
            .contains("private words")
    );
    assert_eq!(saved(), before);
}

#[test]
fn a_conversation_open_in_the_repl_cannot_be_removed() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    let dir = tempfile::tempdir().unwrap();
    let mut repl = cli(&dir, "http://127.0.0.1:1")
        .arg("--repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = repl.stdin.take().unwrap();
    let mut stderr = BufReader::new(repl.stderr.take().unwrap());
    // /new creates the transcript before any prompt.
    stdin.write_all(b"/new\n").unwrap();
    let mut line = String::new();
    while !line.contains("New conversation") {
        line.clear();
        assert_ne!(stderr.read_line(&mut line).unwrap(), 0);
    }
    let run = |args: &[&str]| {
        let out = cli(&dir, "").arg("sessions").args(args).output().unwrap();
        (
            out.status.success(),
            String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap(),
        )
    };
    let id = run(&[]).1[..8].to_owned();
    let (ok, message) = run(&["rm", &id]);
    assert!(!ok && message.contains("session is busy"), "{message}");
    assert!(run(&[]).1.contains(&id));
    drop(stdin);
    std::io::copy(&mut stderr, &mut std::io::sink()).unwrap();
    assert!(repl.wait().unwrap().success());
    assert!(run(&["rm", &id]).0);
    assert!(run(&[]).1.is_empty());
}
