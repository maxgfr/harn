use super::*;

#[test]
fn http_errors_include_safe_bounded_detail() {
    use harn::provider::{Provider, Request, openai_chat::OpenAiChat};
    let bodies = vec![
        (400, json!({"error":{"message":"invalid model for Bearer other-token and (sk-other) using fixture-key, api_key = hidden-example"}}).to_string()),
        (403, format!("gateway error {}END", "é".repeat(300))),
    ];
    let (base, server) = server(bodies);
    let p = OpenAiChat::new(
        "custom/test".parse().unwrap(),
        base,
        Some("fixture-key".into()),
    );
    let run = || {
        p.stream(
            &Request {
                system: String::new(),
                session_id: String::new(),
                messages: vec![],
                tools: vec![],
                max_tokens: 10,
                reasoning: None,
            },
            &mut |_| {},
            &Default::default(),
        )
        .unwrap_err()
        .to_string()
    };
    let first = run();
    assert!(first.contains("invalid model") && first.contains("HTTP 400"));
    for secret in [
        "other-token",
        "sk-other",
        "fixture-key",
        "hidden-example",
        "authorization",
        "{\"error\"",
    ] {
        assert!(!first.contains(secret));
    }
    let second = run();
    assert!(second.contains("gateway error") && second.contains("HTTP 403"));
    assert_eq!(second.matches('é').count(), 300 - "gateway error ".len());
    assert!(!second.contains("END"));
    server.join().unwrap();
}

#[test]
fn ollama_warns_on_growth_once_after_cold_start_and_doctor_reports_context() {
    let chat = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let show = json!({"model_info":{"general.architecture":"lfm3","lfm3.context_length":262144}})
        .to_string();
    let ps = json!({"models":[{"model":"other","context_length":1},{"model":"lfm:latest","context_length":4096}]}).to_string();
    let (base, server) = server(vec![
        (200, chat.into()),
        (200, show.clone()),
        (200, ps.clone()),
        (200, chat.into()),
        (200, chat.into()),
        (200, ps),
        (200, show.clone()),
        (200, show),
    ]);
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.json"),
        json!({"providers":{"ollama":{"api":"openai-chat","base_url":format!("{base}/v1")}}})
            .to_string(),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harn"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("HARN_HOME", dir.path())
        .args(["--no-session", "--repl", "--quiet", "-m", "ollama/lfm"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "hi\n{}\nhi\n/quit",
        "word ".repeat(5000)
    )
    .unwrap();
    let out = child.wait_with_output().unwrap();
    let errors = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{errors}");
    assert_eq!(errors.matches("Ollama loaded 4096 tokens").count(), 1);
    assert!(errors.contains("OLLAMA_CONTEXT_LENGTH=32768"));
    let doctor = Command::new(env!("CARGO_BIN_EXE_harn"))
        .env("HARN_HOME", dir.path())
        .env("HARN_CLAUDE_BIN", dir.path().join("missing"))
        .arg("doctor")
        .output()
        .unwrap();
    let text = String::from_utf8(doctor.stdout).unwrap();
    assert!(
        text.contains("lfm:latest: loaded 4096 tokens, model maximum 262144"),
        "{text}"
    );
    let requests = server.join().unwrap();
    assert!(requests[1].line.starts_with("POST /api/show "));
    assert_eq!(
        serde_json::from_str::<Value>(&requests[1].body).unwrap()["model"],
        "lfm"
    );
    assert!(requests[2].line.starts_with("GET /api/ps "));
    assert!(requests[3].line.starts_with("POST /v1/chat/completions "));
    assert!(requests[4].line.starts_with("POST /v1/chat/completions "));
}
