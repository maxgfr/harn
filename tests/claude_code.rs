use harn::{
    agent::{Agent, AgentEvent},
    backend::{Backend, claude_code::ClaudeCode},
    config::ClaudeCodeConfig,
    message::{Block, Usage},
    provider::Event,
};
use std::{fs, sync::atomic::Ordering, thread, time::Duration};

fn agent(dir: &tempfile::TempDir) -> Agent {
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let backend = ClaudeCode::new(
        ClaudeCodeConfig {
            permission_mode: "plan".into(),
            args: vec!["--no-chrome".into()],
        },
        true,
    )
    .with_bin(bin);
    Agent::with_backend(
        Backend::ClaudeCode(backend),
        "claude-code/sonnet".parse().unwrap(),
        vec![],
        dir.path().into(),
    )
}

#[test]
fn stream_display_usage_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let mut events = Vec::new();
    agent.prompt("first", &mut |e| events.push(e)).unwrap();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Provider(Event::TextDelta(s)) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Checking.Done.");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolStart { name, args, .. } if name == "Read" && args["file_path"] == "sample.txt")));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolEnd { id, output, is_error: false } if id == "toolu_1" && output == "sample")));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::TurnEnd { usage, status, .. } if *usage == Usage { input:100, output:20, cache_read:30, cache_write:5 } && status.contains("$0.0123"))));
    assert_eq!(
        agent.messages[1].content,
        vec![Block::Text {
            text: "Checking.Done.".into()
        }]
    );
    let Backend::ClaudeCode(backend) = &agent.backend else {
        panic!("wrong backend")
    };
    assert_eq!(backend.session_id.as_deref(), Some("fixture-session"));
    let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(args.contains("--permission-mode\nplan\n"));
    assert!(args.contains("--no-chrome\n"));
    assert!(args.contains("--include-partial-messages\n"));
    assert!(!args.contains("--resume"));
    agent.prompt("follow up", &mut |_| {}).unwrap();
    assert!(
        fs::read_to_string(dir.path().join("args.txt"))
            .unwrap()
            .contains("--resume\nfixture-session\n")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("prompt.txt")).unwrap(),
        "follow up"
    );
    assert_eq!(agent.messages.len(), 4);
}

#[test]
fn reports_error_and_cancels_group() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let mut seen = false;
    assert!(
        agent
            .prompt("error", &mut |e| {
                if matches!(e, AgentEvent::Error(s) if s.contains("fixture error")) {
                    seen = true;
                }
            })
            .is_err()
    );
    assert!(seen);
    let cancel = agent.cancel.clone();
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        cancel.store(true, Ordering::Relaxed);
    });
    agent.prompt("cancel", &mut |_| {}).unwrap();
    trigger.join().unwrap();
    thread::sleep(Duration::from_secs(2));
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn cli_config_permission_override_and_api_key_flag() {
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    fs::write(
        dir.path().join("config.json"),
        r#"{"claude_code":{"permission_mode":"plan","args":["--no-chrome"]}}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_harn"))
            .env("HARN_HOME", dir.path())
            .env("HARN_CLAUDE_BIN", &bin)
            .env("ANTHROPIC_API_KEY", "fixture-key")
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .args(["-m", "claude-code/sonnet"])
            .args(args)
            .arg("hello")
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("may bill ANTHROPIC_API_KEY"));
    assert!(!stderr.contains("fixture-key"));
    assert_eq!(
        fs::read_to_string(dir.path().join("api-key-state.txt")).unwrap(),
        "present"
    );
    assert!(
        fs::read_to_string(dir.path().join("args.txt"))
            .unwrap()
            .contains("--permission-mode\nplan\n")
    );
    let output = run(&[
        "--claude-strip-api-key",
        "--claude-permission-mode",
        "acceptEdits",
    ]);
    assert!(output.status.success());
    assert_eq!(
        fs::read_to_string(dir.path().join("api-key-state.txt")).unwrap(),
        "absent"
    );
    assert!(
        fs::read_to_string(dir.path().join("args.txt"))
            .unwrap()
            .contains("--permission-mode\nacceptEdits\n")
    );
}
