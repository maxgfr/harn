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
    // An empty variable is no choice: the one of the configuration counts.
    run(&[], Some(""));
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

/// A harn command with an isolated home and no credentials or Claude CLI.
fn isolated(home: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
    c.env_clear()
        .env("HOME", home)
        .env("HARN_HOME", home.join(".harn"))
        .env("PATH", "/usr/bin:/bin")
        .env("HARN_CLAUDE_BIN", home.join("missing-claude"))
        .env("HARN_OFFLINE", "1")
        .current_dir(home)
        .stdin(std::process::Stdio::null());
    c
}

#[test]
fn model_command_lists_usable_routes_and_saves_the_default() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let fake = home.join("claude");
    std::fs::write(&fake, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let claude = fake.to_str().unwrap();
    let run = |args: &[&str]| {
        let out = isolated(&home)
            .env("HARN_CLAUDE_BIN", claude)
            .env("ZAI_API_KEY", "x")
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let (ok, list) = run(&["model"]);
    assert!(ok, "{list}");
    assert!(
        list.contains("default model in use: claude-code/sonnet"),
        "{list}"
    );
    for model in ["claude-code/opus", "claude-code/haiku", "zai/glm-5.4"] {
        assert!(list.contains(model), "{list}");
    }
    assert!(!list.contains("anthropic/claude-opus-5-6"), "{list}");
    let (ok, saved) = run(&["model", "zai/glm-5.4"]);
    assert!(
        ok && saved.contains("Default model: zai/glm-5.4"),
        "{saved}"
    );
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join(".harn/config.json")).unwrap()).unwrap();
    assert_eq!(config["default_model"], "zai/glm-5.4");
    assert!(
        run(&["model"])
            .1
            .contains("default model in use: zai/glm-5.4")
    );
    let (ok, bad) = run(&["model", "nowhere/x"]);
    assert!(!ok, "{bad}");
    // Off a terminal, /model keeps printing the current model.
    let mut repl = isolated(&home)
        .env("ZAI_API_KEY", "x")
        .args(["--repl", "-m", "zai/glm-5.4"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    repl.stdin
        .take()
        .unwrap()
        .write_all(b"/model\n/models\n/quit\n")
        .unwrap();
    let out = repl.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("Model: zai/glm-5.4 (use /model PROVIDER/MODEL to switch)"),
        "{err}"
    );
    assert!(
        err.lines()
            .any(|l| l.contains("zai/glm-5.4 ") && l.ends_with("  current")),
        "{err}"
    );
}

#[test]
fn config_set_unset_validates_and_drives_the_default_model() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let out = isolated(&home)
            .envs(env.iter().copied())
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    // With no route at all, the built-in default stays.
    assert!(
        run(&["config"], &[])
            .1
            .contains("default model in use: anthropic/")
    );
    // The first available route is used when nothing is configured.
    let (_, doctor) = run(&["doctor"], &[("OPENROUTER_API_KEY", "x")]);
    assert!(
        doctor.contains("Default model: openrouter/anthropic/"),
        "{doctor}"
    );
    let fake = home.join("claude");
    std::fs::write(&fake, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let claude = fake.to_str().unwrap();
    let (_, doctor) = run(&["doctor"], &[("HARN_CLAUDE_BIN", claude)]);
    assert!(
        doctor.contains("Default model: claude-code/sonnet"),
        "{doctor}"
    );
    let (_, doctor) = run(
        &["doctor"],
        &[("HARN_CLAUDE_BIN", claude), ("ANTHROPIC_API_KEY", "x")],
    );
    assert!(doctor.contains("Default model: anthropic/"), "{doctor}");

    assert!(run(&["config", "set", "default_model", "ollama/qwen3"], &[]).0);
    assert!(
        run(
            &["config", "set", "claude_code.permission_mode", "plan"],
            &[]
        )
        .0
    );
    let (ok, error) = run(&["config", "set", "reasoning", "bogus"], &[]);
    assert!(!ok && error.contains("reasoning must be one of"), "{error}");
    let (ok, error) = run(&["config", "set", "max_cost_usd", "\"lots\""], &[]);
    assert!(!ok && error.contains("invalid max_cost_usd"), "{error}");
    let provider = |api: &str| format!(r#"{{"api":"{api}","base_url":"http://127.0.0.1:1"}}"#);
    for (key, value, why) in [
        ("sandbox", "strict", "sandbox must be off, workspace"),
        ("aliases.fast", "no-slash", "alias fast:"),
        ("providers.mine", &provider("soap"), "api must be one of"),
    ] {
        let (ok, error) = run(&["config", "set", key, value], &[]);
        assert!(!ok && error.contains(why), "{error}");
    }
    let path = home.join(".harn/config.json");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({"default_model":"ollama/qwen3","claude_code":{"permission_mode":"plan"}})
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let (_, shown) = run(&["config"], &[("HARN_CLAUDE_BIN", claude)]);
    assert!(
        shown.contains("default model in use: ollama/qwen3"),
        "{shown}"
    );
    assert!(run(&["config", "unset", "default_model"], &[]).0);
    assert!(
        run(&["config"], &[])
            .1
            .contains("default model in use: anthropic/")
    );
    assert!(!run(&["config", "set", "only-key"], &[]).0);
    // A bad value saved by an older version blocks neither other edits nor its repair.
    let old = r#"{"sandbox":"strict","aliases":{"old":"no-slash","older":"none"}}"#;
    std::fs::write(&path, old).unwrap();
    assert!(run(&["config", "set", "display", "verbose"], &[]).0);
    for value in ["best-effort", "off", "workspace"] {
        assert!(run(&["config", "set", "sandbox", value], &[]).0);
    }
    for (key, value) in [
        ("aliases.fast", "ollama/qwen3"),
        ("aliases.old", "ollama/qwen3"),
        ("providers.mine", &provider("openai-chat")),
    ] {
        assert!(run(&["config", "set", key, value], &[]).0);
    }
}

#[test]
fn skills_from_codex_home_and_project_claude_directory() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let skill = |dir: std::path::PathBuf, name: &str| {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(
            dir.join(name).join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name} skill\n---\nBody\n"),
        )
        .unwrap();
    };
    skill(home.join("codex/skills"), "from-codex");
    let project = home.join("project");
    skill(project.join(".claude/skills"), "from-claude-project");
    let out = isolated(&home)
        .env("CODEX_HOME", home.join("codex"))
        .current_dir(&project)
        .arg("skills")
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&out.stdout);
    assert!(
        listing.contains("/from-codex") && listing.contains("[user]"),
        "{listing}"
    );
    assert!(
        listing.contains("/from-claude-project") && listing.contains("[project]"),
        "{listing}"
    );
}

/// Serve one Anthropic-style reply and return the request head.
fn anthropic_once() -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let (mut head, mut length) = (String::new(), 0);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
            head.push_str(&line);
        }
        reader
            .by_ref()
            .take(length)
            .read_to_end(&mut vec![])
            .unwrap();
        let events = [
            r#"{"type":"message_start","message":{"usage":{"input_tokens":1}}}"#,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"pong"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
            r#"{"type":"message_stop"}"#,
        ];
        let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
        write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        head.to_ascii_lowercase()
    });
    (url, handle)
}

#[test]
fn saved_keys_authenticate_compatible_endpoints_and_env_wins() {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let save = |provider: &str, key: &str| {
        let mut child = isolated(&home)
            .args(["key", "set", provider])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(key.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    };
    save("proxy", "saved-secret\n");
    let list = isolated(&home).args(["key", "list"]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(list.contains("proxy") && list.contains("saved") && !list.contains("saved-secret"));
    let ask = |env: &[(&str, &str)]| {
        let (url, server) = anthropic_once();
        std::fs::write(
            home.join(".harn/config.json"),
            format!(r#"{{"providers":{{"proxy":{{"api":"anthropic","base_url":"{url}","api_key_env":"PROXY_API_KEY"}}}}}}"#),
        )
        .unwrap();
        let out = isolated(&home)
            .envs(env.iter().copied())
            .args(["-q", "--no-session", "-m", "proxy/test", "ping"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "pong",
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        server.join().unwrap()
    };
    let head = ask(&[]);
    assert!(
        head.contains("x-api-key: saved-secret")
            && head.contains("authorization: bearer saved-secret"),
        "{head}"
    );
    let head = ask(&[("PROXY_API_KEY", "env-secret")]);
    assert!(
        head.contains("x-api-key: env-secret") && !head.contains("saved-secret"),
        "{head}"
    );
    let rm = isolated(&home)
        .args(["key", "rm", "proxy"])
        .output()
        .unwrap();
    assert!(rm.status.success());
    let out = isolated(&home)
        .args(["-q", "--no-session", "-m", "zai/glm", "ping"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("harn key set zai"));
}

#[test]
fn saved_keys_count_as_usable_routes() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let run = |args: &[&str], input: &str| {
        use std::io::Write;
        let mut child = isolated(&home)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let default = |expected: &str| {
        let (_, config) = run(&["config"], "");
        assert!(
            config.contains(&format!("default model in use: {expected}")),
            "{config}"
        );
        let (usable, doctor) = run(&["doctor"], "");
        assert!(usable, "{doctor}");
        assert!(!doctor.contains("secret"), "{doctor}");
        doctor
    };
    assert!(run(&["key", "set", "zai"], "secret").0);
    assert!(default("zai/").contains("✓ ZAI_API_KEY: not set, key saved"));
    assert!(run(&["key", "set", "openrouter"], "secret").0);
    default("openrouter/anthropic/");
    assert!(run(&["key", "set", "anthropic"], "secret").0);
    default("anthropic/claude-");
}

#[test]
fn an_open_socket_without_input_does_not_block_a_prompt() {
    use std::{
        io::Write,
        os::{fd::OwnedFd, unix::net::UnixStream},
        process::Stdio,
    };
    let home = tempfile::tempdir().unwrap();
    let run = |stdin: Stdio| {
        std::process::Command::new(env!("CARGO_BIN_EXE_harn"))
            .args(["-q", "--no-session", "hello"])
            .env("HARN_HOME", home.path())
            .env("HOME", home.path())
            .env("HARN_MODEL", "ollama/none")
            .env("OLLAMA_HOST", "http://127.0.0.1:9")
            .env("HARN_OFFLINE", "1")
            .current_dir(home.path())
            .stdin(stdin)
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    // The way agents start commands: the other end stays open and silent.
    let (_open, socket) = UnixStream::pair().unwrap();
    let out = run(OwnedFd::from(socket).into())
        .wait_with_output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("going on without it"), "{err}");
    // A socket that does send something is read, without a word.
    let (mut open, socket) = UnixStream::pair().unwrap();
    let child = run(OwnedFd::from(socket).into());
    open.write_all(b"more").unwrap();
    drop(open);
    let err = child.wait_with_output().unwrap().stderr;
    assert!(!String::from_utf8_lossy(&err).contains("standard input"));
    // A pipe is waited for: its program can be slow.
    let mut child = run(Stdio::piped());
    std::thread::sleep(std::time::Duration::from_millis(3_500));
    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    let err = child.wait_with_output().unwrap().stderr;
    assert!(String::from_utf8_lossy(&err).contains("waiting for piped input"));
}

#[test]
fn settings_and_keys_saved_at_the_same_time_are_all_kept() {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..8).map(|n| format!("p{n}")).collect();
    let mut children = Vec::new();
    for name in &names {
        let alias = format!("aliases.{name}");
        children.push(
            isolated(home.path())
                .args(["config", "set", &alias, "openai/x"])
                .spawn(),
        );
        let mut key = isolated(home.path());
        let mut child = key
            .args(["key", "set", name])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"secret\n").unwrap();
        children.push(Ok(child));
    }
    for child in children {
        assert!(child.unwrap().wait().unwrap().success());
    }
    for file in ["config.json", "keys.json"] {
        let text = std::fs::read_to_string(home.path().join(".harn").join(file)).unwrap();
        for name in &names {
            assert!(
                text.contains(&format!("\"{name}\"")),
                "{file} {name}: {text}"
            );
        }
    }
}

#[test]
fn key_list_and_the_default_model_know_every_provider() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".harn")).unwrap();
    std::fs::write(
        home.path().join(".harn/config.json"),
        r#"{"providers":{"acme":{"api":"openai-chat","base_url":"https://acme.test","api_key_env":"ACME_KEY"}}}"#,
    )
    .unwrap();
    let run = |args: &[&str], env: (&str, &str)| {
        let out = isolated(home.path()).args(args).env(env.0, env.1).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let list = run(&["key", "list"], ("ACME_KEY", "x"));
    let acme = list.lines().find(|l| l.contains("acme")).unwrap();
    assert!(acme.contains("ACME_KEY"), "{list}");
    // OpenRouter writes this version with a dot.
    let doctor = run(&["doctor"], ("OPENROUTER_API_KEY", "x"));
    assert!(
        doctor.contains("openrouter/anthropic/claude-sonnet-5.6"),
        "{doctor}"
    );
}
