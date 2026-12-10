use std::process::Command;

#[test]
fn version() {
    let output = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .arg("--version")
    .output()
    .expect("run harn --version");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).expect("UTF-8 version output"),
        format!("harn {}\n", harn::VERSION)
    );
}

#[test]
fn help() {
    let output = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .arg("--help")
    .output()
    .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("--model")
    );
}

#[test]
fn doctor_empty_home_and_missing_keys() {
    let dir = tempfile::tempdir().unwrap();
    let output = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", dir.path())
    .env("PATH", "")
    .env_remove("HARN_MODEL")
    .env_remove("ANTHROPIC_API_KEY")
    .env_remove("OPENAI_API_KEY")
    .env_remove("OPENROUTER_API_KEY")
    .env_remove("HARN_CLAUDE_BIN")
    .arg("doctor")
    .output()
    .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("✓ HARN_HOME writable"));
    assert!(stdout.contains("ANTHROPIC_API_KEY: not set"));
    assert!(stdout.contains("OPENAI_API_KEY: not set"));
    assert!(stdout.contains("OPENROUTER_API_KEY: not set"));
    assert!(stdout.contains("ChatGPT sign-in: not configured"));
    assert!(stdout.contains("claude binary not found"));
    assert!(stdout.contains("Ollama reachable"));
    assert!(stdout.contains("bash present"));
    assert_eq!(output.status.success(), stdout.contains("✓ Ollama"));
    assert!(output.stderr.is_empty());
}

#[test]
fn json_reports_missing_credentials_without_creating_session() {
    let dir = tempfile::tempdir().unwrap();
    let output = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", dir.path())
    .env_remove("ANTHROPIC_API_KEY")
    .env_remove("HARN_FORCE_REPL")
    .stdin(std::process::Stdio::null())
    .args(["--json", "-m", "anthropic/test", "hello"])
    .output()
    .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let lines: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines[0]["type"], "error");
    assert_eq!(lines.last().unwrap()["type"], "result");
    assert_eq!(lines.last().unwrap()["data"]["is_error"], true);
    assert!(lines.last().unwrap()["data"]["session"].is_null());
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(
        errors.contains("ANTHROPIC_API_KEY")
            && errors.contains("harn login chatgpt")
            && errors.contains("-m claude-code/sonnet")
    );
    assert!(!dir.path().join("sessions").exists());
}

#[test]
fn rejects_invalid_reasoning_settings() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    let run = |args: &[&str], env: Option<&str>| {
        let mut command = {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        };
        command
            .env("HARN_HOME", dir.path())
            .env_remove("HARN_REASONING")
            .env_remove("HARN_FORCE_REPL")
            .stdin(std::process::Stdio::null());
        if let Some(env) = env {
            command.env("HARN_REASONING", env);
        }
        let output = command.args(args).arg("hello").output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("reasoning must be one of"));
    };
    run(&["--reasoning", "invalid"], None);
    run(&[], Some("invalid"));
    std::fs::write(config, r#"{"reasoning":"invalid"}"#).unwrap();
    run(&[], None);
}

#[test]
fn rejects_untrusted_home_before_config() {
    let dir = tempfile::tempdir().unwrap();
    for home in ["", ".", "/a-missing-home-directory-for-harn-tests"] {
        let out = {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        }
        .current_dir(dir.path())
        .env_remove("HARN_HOME")
        .env("HOME", home)
        .arg("sessions")
        .output()
        .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("HOME must be"));
    }
    assert!(!dir.path().join(".harn").exists());
    let out = {
        // These tests cover the four-tool mode; tests/freehand.rs covers the default.
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env("HARN_MODE", "tools");
        c
    }
    .env("HARN_HOME", "relative")
    .arg("sessions")
    .output()
    .unwrap();
    assert!(!out.status.success());
}

#[test]
fn repl_reports_incomplete_input_and_command_failures() {
    use std::{io::Write, process::Stdio};
    let dir = tempfile::tempdir().unwrap();
    for mode in [vec!["--repl"], vec!["--repl", "--json"]] {
        for (input, expected) in [
            ("/unknown\n/quit\n", "Unknown command"),
            ("unfinished\\\n", "incomplete multiline"),
        ] {
            let mut child = {
                // These tests cover the four-tool mode; tests/freehand.rs covers the default.
                let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
                c.env("HARN_MODE", "tools");
                c
            }
            .args(&mode)
            .env("HARN_HOME", dir.path())
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
        }
    }
}

#[test]
fn history_lists_filters_limits_and_clears_across_directories() {
    use serde_json::{Value, json};
    use std::{fs, process::Stdio};
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().canonicalize().unwrap();
    let other = cwd.join("other");
    fs::create_dir(&other).unwrap();
    let path = cwd.join("history.jsonl");
    // Piped rows keep their full text instead of a terminal width.
    let long = &format!(" {}", "x".repeat(100));
    let entries: Vec<_> = (0..26)
        .map(|i| {
            json!({
                "ts": 3600+i, "cwd": if i==24 { &other } else { &cwd },
                "session": if i==25 { None } else { Some("abc12345") },
                "model":"fixture/test", "text":format!("prompt {i}{}\nsearch {}",if i==25 { long } else { "" },i%2)
            })
        })
        .collect();
    fs::write(
        &path,
        entries.iter().map(|e| format!("{e}\n")).collect::<String>(),
    )
    .unwrap();
    let call = |args: &[&str]| {
        {
            // These tests cover the four-tool mode; tests/freehand.rs covers the default.
            let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
            c.env("HARN_MODE", "tools");
            c
        }
        .env("HARN_HOME", &cwd)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .arg("history")
        .args(args)
        .output()
        .unwrap()
    };
    let list = |args: &[&str]| {
        let out = call(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let default = list(&["--json"]);
    let rows: Vec<Value> = default
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 20);
    assert_eq!(rows[0], entries[5]);
    assert_eq!(rows.last().unwrap(), &entries[25]);
    assert!(!rows.contains(&entries[24]));
    let matches = list(&["--all", "search 0", "-n", "2", "--json"]);
    let rows: Vec<Value> = matches
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows, [entries[22].clone(), entries[24].clone()]);
    let view = list(&["-n", "2"]);
    assert_eq!(
        view.lines().collect::<Vec<_>>(),
        [
            "01:00  abc12345  prompt 23",
            format!("01:00  -  prompt 25{long}").as_str(),
            "resume with: harn -r <session>"
        ]
    );
    assert!(list(&["--json", "nothing"]).is_empty());
    assert!(!call(&["--clear"]).status.success());
    assert!(path.exists());
    list(&["--clear", "--yes"]);
    assert!(!path.exists());
}
