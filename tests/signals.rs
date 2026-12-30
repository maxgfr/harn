//! What a signal that ends harn leaves behind: nothing.
use nix::libc;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[path = "support/sse.rs"]
mod mock;

const SLEEP: &str = "echo $$ > pid.new; mv pid.new pid; exec sleep 60";

fn bash(command: &str) -> Vec<Value> {
    let args = json!({"command":command,"description":"Probe"}).to_string();
    vec![
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"bash","arguments":args}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        json!("[DONE]"),
    ]
}

fn cli(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_harn"));
    command
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("HARN_HOME", home)
        .env("HARN_OFFLINE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in ["MODE", "MODEL", "DEPTH", "SANDBOX", "FORCE_REPL", "PARENT"] {
        command.env_remove(format!("HARN_{name}"));
    }
    command
}

fn until<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = done() {
            return value;
        }
        assert!(Instant::now() < end, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Send `signal` to the run once its command works. The run and the command both end.
fn ends(mut command: Command, home: &Path, signal: i32) {
    let send = |pid: i32, signal: i32| {
        // SAFETY: a plain system call.
        unsafe { libc::kill(pid, signal) == 0 }
    };
    let mut child = command.spawn().unwrap();
    let pid: i32 = until("the command starts", || {
        fs::read_to_string(home.join("pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    });
    assert!(send(pid, 0));
    drop(child.stdout.take());
    assert!(send(child.id() as i32, signal));
    let status = until("harn ends", || child.try_wait().unwrap());
    assert_eq!(status.code(), Some(128 + signal));
    until("the command ends", || (!send(pid, 0)).then_some(()));
    fs::remove_file(home.join("pid")).unwrap();
}

#[test]
fn a_command_ends_with_the_run() {
    let home = tempfile::tempdir().unwrap();
    for signal in [libc::SIGTERM, libc::SIGHUP] {
        let (url, _server) = mock::server(vec![bash(SLEEP)]);
        let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
        fs::write(home.path().join("config.json"), config.to_string()).unwrap();
        ends(cli(home.path(), &["-q", "go"]), home.path(), signal);
    }
    // The transcript is closed: the interrupted call has its result.
    for folder in fs::read_dir(home.path().join("sessions")).unwrap() {
        for file in fs::read_dir(folder.unwrap().path()).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|e| e == "jsonl") {
                let text = fs::read_to_string(path).unwrap();
                assert!(text.contains("tool_result") && text.contains("cancelled"));
            }
        }
    }
}

#[test]
fn a_helper_ends_with_the_run_and_ends_its_own_command() {
    let home = tempfile::tempdir().unwrap();
    let helper = bash("\"$HARN\" -q --no-session inner");
    let (url, _server) = mock::server(vec![helper, bash(SLEEP)]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let run = cli(home.path(), &["-q", "--no-session", "outer"]);
    ends(run, home.path(), libc::SIGTERM);
}

#[test]
fn a_command_that_ignores_the_signal_ends_with_its_helper() {
    let home = tempfile::tempdir().unwrap();
    let helper = bash("\"$HARN\" -q --no-session inner");
    let stubborn = "trap '' TERM; echo $$ > pid.new; mv pid.new pid; while :; do sleep 0.1; done";
    let (url, _server) = mock::server(vec![helper, bash(stubborn)]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let run = cli(home.path(), &["-q", "--no-session", "outer"]);
    ends(run, home.path(), libc::SIGTERM);
}

#[test]
fn the_exit_code_names_the_signal_when_nobody_reads_the_output() {
    let home = tempfile::tempdir().unwrap();
    let (url, _server) = mock::server(vec![bash(SLEEP)]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let mut run = cli(home.path(), &["--json", "--no-session", "go"]);
    run.stdout(Stdio::piped());
    ends(run, home.path(), libc::SIGTERM);
}

#[test]
fn claude_can_end_its_shells_before_it_ends() {
    let home = tempfile::tempdir().unwrap();
    // Like the CLI, it runs commands in groups of their own.
    let script = format!(
        "#!/bin/bash\ncat > /dev/null\nset -m\n(exec bash -c '{SLEEP}') &\ntrap \"kill -9 $!; exit 143\" TERM\nwait\n"
    );
    let claude = home.path().join("claude");
    fs::write(&claude, script).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    let mut run = cli(home.path(), &["-q", "-m", "claude-code/sonnet", "go"]);
    run.env("HARN_CLAUDE_BIN", &claude);
    ends(run, home.path(), libc::SIGTERM);
}

#[test]
fn a_run_whose_server_is_gone_does_not_start() {
    let home = tempfile::tempdir().unwrap();
    let (url, server) = mock::server(vec![
        bash("echo parent=${HARN_PARENT-none}"),
        vec![
            json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
    ]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let run = |parent: u32| {
        cli(home.path(), &["-q", "--no-session", "go"])
            .env("HARN_PARENT", parent.to_string())
            .stderr(Stdio::piped())
            .output()
            .unwrap()
    };
    let out = run(1);
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("server that started this run is gone"));
    // What the run starts has another parent: it does not follow the server.
    assert!(run(std::process::id()).status.success());
    let requests = server.join().unwrap();
    assert!(requests[1].to_string().contains("parent=none"));
}
