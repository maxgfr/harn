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
    assert!(events.iter().any(|e| matches!(e, AgentEvent::TurnEnd { usage, status, context_tokens:None, .. } if *usage == Usage { input:100, output:20, cache_read:30, cache_write:5 } && status.contains("session ≈$0.01 api-equiv") && status.contains("top-level"))));
    assert_eq!(
        agent.messages[1].content,
        vec![Block::Text {
            text: "Done.".into()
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
fn notes_reach_a_resumed_claude_session_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let sent = || fs::read_to_string(dir.path().join("prompt.txt")).unwrap();
    agent.prompt("first", &mut |_| {}).unwrap();
    agent.note("The user ran /undo").unwrap();
    agent.note("The user ran a command").unwrap();
    agent.prompt("second", &mut |_| {}).unwrap();
    let notes = "[harn] The user ran /undo\n\n[harn] The user ran a command";
    assert_eq!(sent(), format!("{notes}\n\nsecond"));
    agent.note("The user ran /undo").unwrap();
    // A slash command only works at the start.
    agent.prompt("/compact", &mut |_| {}).unwrap();
    assert_eq!(sent(), "/compact\n\n[harn] The user ran /undo");
    agent.prompt("last", &mut |_| {}).unwrap();
    assert_eq!(sent(), "last");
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
fn another_server_behind_the_claude_route_is_announced() {
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    for (url, warned) in [
        ("https://user:secret@example.com/anthropic", true),
        ("https://api.anthropic.com/", false),
        ("", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_harn"))
            .env("HARN_HOME", dir.path().join("harn"))
            .env("HARN_CLAUDE_BIN", &bin)
            .env("ANTHROPIC_BASE_URL", url)
            .current_dir(dir.path())
            .args(["-m", "claude-code/sonnet", "--no-session", "hello"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(stderr.contains("ANTHROPIC_BASE_URL is set"), warned);
        assert!(!stderr.contains("secret"));
    }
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
        {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        }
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

#[test]
fn reports_bounded_stderr_tail() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let error = agent
        .prompt("stderr-error", &mut |_| {})
        .unwrap_err()
        .to_string();
    assert!(error.ends_with("fixture not logged in"));
    assert!(error.len() < 4300);
}

#[test]
fn cli_resumes_persisted_claude_id() {
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let run = |args: &[&str]| {
        {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        }
        .env("HARN_HOME", dir.path().join("harn"))
        .env("HARN_CLAUDE_BIN", &bin)
        .env_remove("HARN_FORCE_REPL")
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .args(args)
        .output()
        .unwrap()
    };
    let first = run(&["-m", "claude-code/sonnet", "--json", "first"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = run(&["-c", "--json", "follow up"]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        fs::read_to_string(dir.path().join("args.txt"))
            .unwrap()
            .contains("--resume\nfixture-session\n")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("prompt.txt")).unwrap(),
        "follow up"
    );
}

#[test]
fn repl_interrupt_resets_cancel_flag() {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::Instant,
    };
    let dir = tempfile::tempdir().unwrap();
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let mut child = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", dir.path().join("harn"))
    .env("HARN_CLAUDE_BIN", &bin)
    .current_dir(dir.path())
    .args(["-m", "claude-code/sonnet", "--repl", "--no-session"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"cancel\n").unwrap();
    let start = Instant::now();
    while fs::read_to_string(dir.path().join("prompt.txt")).unwrap_or_default() != "cancel" {
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Claude fixture did not receive prompt");
        }
        thread::sleep(Duration::from_millis(10));
    }
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap()),
        nix::sys::signal::Signal::SIGINT,
    )
    .unwrap();
    input.write_all(b"second\n/quit\n").unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("turn cancelled"));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "Checking.\nDone.\n"
    );
    assert!(
        fs::read_to_string(dir.path().join("prompt.txt"))
            .unwrap()
            .ends_with("Current user request:\nsecond")
    );
    assert!(!dir.path().join("survived").exists());
}

#[test]
fn cli_reasoning_becomes_the_effort_level_of_each_turn() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let dir = tempfile::tempdir().unwrap();
    let bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let mut child = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", dir.path().join("harn"))
    .env("HARN_CLAUDE_BIN", &bin)
    .env_remove("ANTHROPIC_API_KEY")
    .current_dir(dir.path())
    .args([
        "-m",
        "claude-code/sonnet",
        "--repl",
        "--no-session",
        "--sandbox",
        "--reasoning",
        "high",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"first\n/reasoning low\n/new\nsecond\n/quit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "Checking.\nDone.\nChecking.\nDone.\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr)
            .matches("Claude Code manages its own sandbox")
            .count(),
        1
    );
    let args = fs::read_to_string(dir.path().join("all-args.txt")).unwrap();
    let levels: Vec<_> = args.split("--effort\n").skip(1).collect();
    assert_eq!(levels.len(), 2, "{args}");
    assert!(levels[0].starts_with("high\n") && levels[1].starts_with("low\n"));
}

#[test]
fn background_work_may_end_after_the_first_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let mut shown = String::new();
    let mut total = Usage::default();
    agent
        .prompt("background", &mut |event| match event {
            AgentEvent::Provider(Event::TextDelta(text)) => shown.push_str(&text),
            AgentEvent::TurnEnd { usage, .. } => total = usage,
            _ => {}
        })
        .unwrap();
    assert_eq!(shown, "Started.\n\nFinished.");
    let text = shown;
    assert_eq!(agent.messages[1].content, vec![Block::Text { text }]);
    assert_eq!((total.input, total.output), (15, 3));
    // The CLI reports a running total.
    assert!((agent.meter.session_cost().unwrap() - 0.015).abs() < 1e-9);
}

#[test]
fn a_long_run_may_stream_more_than_one_response() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    agent.prompt("long-run", &mut |_| {}).unwrap();
    let text = "Read it all.".into();
    assert_eq!(agent.messages[1].content, vec![Block::Text { text }]);
}

#[test]
fn effort_and_the_budget_left_reach_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let args = || fs::read_to_string(dir.path().join("args.txt")).unwrap();
    agent.prompt("first", &mut |_| {}).unwrap();
    assert!(!args().contains("--effort") && !args().contains("--max-budget-usd"));
    agent.reasoning = Some("xhigh".into());
    agent.meter.max_cost_usd = Some(0.0223);
    agent.prompt("second", &mut |_| {}).unwrap();
    assert!(args().contains("--effort\nxhigh\n"));
    let args = args();
    let left = args.split("--max-budget-usd\n").nth(1).unwrap();
    let left: f64 = left.lines().next().unwrap().parse().unwrap();
    assert!((left - 0.01).abs() < 1e-9, "{left}");
}

#[test]
fn a_failed_prompt_still_counts_what_it_cost() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    agent.meter.max_cost_usd = Some(0.025);
    let mut done = String::new();
    let error = agent
        .prompt("budget", &mut |event| {
            if let AgentEvent::Provider(Event::Done(message)) = event {
                done = format!("{:?}", message.content);
            }
        })
        .unwrap_err();
    // The reason of the CLI, not the limit harn reached because of it.
    assert!(error.to_string().contains("maximum budget"));
    assert!(done.contains("Half done."), "{done}");
    let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(args.contains("--max-budget-usd\n0.025\n"), "{args}");
    assert!((agent.meter.session_cost().unwrap() - 0.03).abs() < 1e-9);
    let text = "Half done.".into();
    assert_eq!(agent.messages[1].content, vec![Block::Text { text }]);
    fs::remove_file(dir.path().join("args.txt")).unwrap();
    let error = agent.prompt("more", &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("--max-cost"), "{error}");
    assert!(!dir.path().join("args.txt").exists());
}

#[test]
fn a_failed_prompt_without_a_total_is_kept_at_an_unknown_cost() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    agent.prompt("no-total", &mut |_| {}).unwrap_err();
    let text = "Half done.".into();
    assert_eq!(agent.messages[1].content, vec![Block::Text { text }]);
    assert_eq!(agent.meter.prompt_usage().output, 2);
    assert_eq!(agent.meter.session_cost(), None);
}

#[test]
fn a_failed_summary_still_counts_what_it_cost() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    agent.prompt("first", &mut |_| {}).unwrap();
    let before = agent.messages.clone();
    let error = agent.compact("fail", &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("maximum budget"), "{error}");
    assert_eq!(agent.messages, before);
    assert!((agent.meter.session_cost().unwrap() - 0.0323).abs() < 1e-9);
}

#[test]
fn a_turn_after_the_first_answer_needs_its_own_result() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let mut shown = String::new();
    let error = agent
        .prompt("background-lost", &mut |event| {
            if let AgentEvent::Provider(Event::TextDelta(text)) = event {
                shown.push_str(&text);
            }
        })
        .unwrap_err();
    assert!(error.to_string().contains("without a successful result"));
    // The empty answer in between does not glue the texts together.
    assert_eq!(shown, "Started.\n\nFinish");
    assert_eq!(agent.messages[1].content, vec![Block::Text { text: shown }]);
}

#[test]
fn a_process_that_closed_its_output_is_not_awaited() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    let start = std::time::Instant::now();
    let error = agent.prompt("closed-output", &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("did not finish promptly"));
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn a_cancelled_prompt_keeps_its_text_and_the_known_cost() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir);
    agent.meter.max_cost_usd = Some(1.0);
    let cancel = agent.cancel.clone();
    agent
        .prompt("slow-text", &mut |event| {
            if matches!(event, AgentEvent::Provider(Event::TextDelta(_))) {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        })
        .unwrap();
    let text = "Partial".into();
    assert_eq!(agent.messages[1].content, vec![Block::Text { text }]);
    agent
        .cancel
        .store(false, std::sync::atomic::Ordering::Relaxed);
    // A limit used to end the session here, with an unknown cost.
    agent.prompt("next", &mut |_| {}).unwrap();
    assert!((agent.meter.session_cost().unwrap() - 0.0123).abs() < 1e-9);
}

#[test]
fn conflicting_claude_extra_arguments_are_rejected_before_spawn() {
    let dir = tempfile::tempdir().unwrap();
    for arg in [
        "--permission-mode=acceptEdits",
        "--dangerously-skip-permissions",
        "--resume",
    ] {
        let config = ClaudeCodeConfig {
            permission_mode: "plan".into(),
            args: vec![arg.into()],
        };
        let backend = ClaudeCode::new(config, true).with_bin(dir.path().join("missing"));
        let mut agent = Agent::with_backend(
            Backend::ClaudeCode(backend),
            "claude-code/test".parse().unwrap(),
            vec![],
            dir.path().to_owned(),
        );
        assert!(
            agent
                .prompt("hello", &mut |_| {})
                .unwrap_err()
                .to_string()
                .contains("managed flag")
        );
    }
}

#[test]
fn parent_fallback_excludes_subagent_and_progress() {
    for (prompt, expected) in [
        ("nested", "Checking.Final.Worker."),
        ("partial-only", "Final."),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = agent(&dir);
        let mut shown = String::new();
        agent
            .prompt(prompt, &mut |event| {
                if let AgentEvent::Provider(Event::TextDelta(text)) = event {
                    shown.push_str(&text);
                }
            })
            .unwrap();
        assert_eq!(shown, expected);
        assert_eq!(
            agent.messages[1].content,
            vec![Block::Text {
                text: "Final.".into()
            }]
        );
    }
}

#[test]
fn exited_parent_with_open_pipes_finishes_and_oversized_record_fails() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = agent(&dir);
    let start = std::time::Instant::now();
    a.prompt("retained-pipes", &mut |_| {}).unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
    let err = agent(&dir).prompt("oversized", &mut |_| {}).unwrap_err();
    assert!(err.to_string().contains("exceeds 8 MiB"));
}
