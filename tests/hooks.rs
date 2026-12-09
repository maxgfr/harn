use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
#[path = "support/sse.rs"]
mod mock;

struct Project {
    _dir: tempfile::TempDir,
    home: PathBuf,
    work: PathBuf,
}
impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let work = dir.path().join("work");
        fs::create_dir_all(home.join(".harn")).unwrap();
        fs::create_dir(&work).unwrap();
        Self {
            _dir: dir,
            home,
            work,
        }
    }
    fn config(&self, data: Value) {
        self.file(&self.home.join(".harn/config.json"), &data);
    }
    fn file(&self, path: &Path, data: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(data).unwrap()).unwrap();
    }
    fn cli(&self, url: &str) -> Command {
        let file = self.home.join(".harn/config.json");
        let mut config: Value = fs::read(&file)
            .ok()
            .map(|b| serde_json::from_slice(&b).unwrap())
            .unwrap_or_else(|| json!({}));
        config["providers"]["fixture"] = json!({"api":"openai-chat","base_url":url});
        self.file(&file, &config);
        let mut c = Command::new(env!("CARGO_BIN_EXE_harn"));
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("HARN_HOME", self.home.join(".harn"))
            .env("HARN_MODEL", "fixture/test")
            .env("OPENAI_BASE_URL", url)
            .env("OPENAI_API_KEY", "fixture-provider-key")
            .env("ANTHROPIC_API_KEY", "fixture-other-key")
            .env("HARN_AUTH_TOKEN", "fixture-auth-token")
            .current_dir(&self.work)
            .stdin(Stdio::null());
        c
    }
    fn command(&self, args: &[&str]) -> Output {
        self.cli("http://127.0.0.1:1").args(args).output().unwrap()
    }
    fn records(&self) -> String {
        let mut text = String::new();
        for dir in fs::read_dir(self.home.join(".harn/sessions")).unwrap() {
            for file in fs::read_dir(dir.unwrap().path()).unwrap() {
                let p = file.unwrap().path();
                if p.extension().is_some_and(|s| s == "jsonl") {
                    text.push_str(&fs::read_to_string(p).unwrap());
                }
            }
        }
        text
    }
}
fn checked(o: Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}
fn failed(o: Output, reason: &str) {
    assert!(!o.status.success());
    let s = String::from_utf8_lossy(&o.stderr);
    assert!(s.contains(reason), "{s}");
}
fn group(cmd: &str) -> Value {
    json!([{"hooks":[{"type":"command","command":cmd}]}])
}
fn text(s: &str) -> Vec<Value> {
    vec![
        json!({"choices":[{"delta":{"content":s},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ]
}
fn calls(batch: &[(&str, Value)]) -> Vec<Value> {
    let calls=batch.iter().enumerate().map(|(i,(name,args))|json!({"index":i,"id":format!("call-{i}"),"type":"function","function":{"name":name,"arguments":args.to_string()}})).collect::<Vec<_>>();
    vec![
        json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":"tool_calls"}]}),
        json!("[DONE]"),
    ]
}
fn spy(response: Value) -> String {
    format!("cat >> events; printf '%s\\n' '{}'", response)
}
fn specific(event: &str, fields: Value) -> Value {
    let mut body = fields;
    body["hookEventName"] = json!(event);
    json!({"hookSpecificOutput":body})
}
fn payloads(p: &Project) -> Vec<Value> {
    fs::read_to_string(p.work.join("events"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
#[test]
fn discovery_imports_matchers_and_strict_gates() {
    let p = Project::new();
    let claude = p.home.join(".claude/settings.json");
    p.config(
        json!({"hooks_import":["claude","codex"],"hooks":{"SessionStart":group("echo native")}}),
    );
    let handler = json!({"type":"command","command":"echo audit","async":false});
    let good = json!({"env":{"not_a_hook":true},"permissions":{"sample":false},"hooks":{
        "PreToolUse":[{"matcher":"Edit, MultiEdit","hooks":[handler,handler]}],
        "PostToolBatch":group("never"),"Stop":[{"hooks":[{"type":"prompt"}]}]
    }});
    p.file(&claude, &good);
    let codex = p.home.join(".codex/hooks.json");
    p.file(&codex, &json!({}));
    let list = checked(p.command(&["hooks"]));
    for want in [
        "echo native",
        "echo audit",
        "duplicate",
        "PostToolBatch",
        "unsupported",
        "1 handlers",
    ] {
        assert!(list.contains(want), "{list}");
    }
    p.file(&codex,&json!({"description":"fixture","hooks":{"PreToolUse":[{},{"matcher":"Edit","hooks":[handler]}]}}));
    let list = checked(p.command(&["hooks"]));
    assert!(list.contains("Codex PreToolUse") && list.contains("apply_patch"));
    for (field, val) in [
        ("if", json!("Bash")),
        ("args", json!([])),
        ("async", json!(true)),
        ("timeout", json!(601)),
    ] {
        let mut bad = good.clone();
        bad["hooks"]["PreToolUse"][0]["hooks"][0][field] = val;
        p.file(&claude, &bad);
        failed(p.command(&["--json", "hello"]), ".hooks[0]");
    }
    let mut bad = good.clone();
    bad["hooks"]["PreToolUse"][0]["matcher"] = json!("(?=Bash)");
    p.file(&claude, &bad);
    failed(p.command(&["--json", "hello"]), "invalid matcher");
    p.file(
        &claude,
        &json!({"disableAllHooks":true,"hooks":good["hooks"]}),
    );
    let list = checked(p.command(&["hooks"]));
    assert!(!list.contains("Claude PreToolUse"));
}
#[test]
fn project_trust_review_change_and_revoke() {
    let p = Project::new();
    let conf = p.work.join(".harn/config.json");
    p.file(&conf, &json!({"hooks":{"Stop":group("echo project")}}));
    fs::create_dir_all(p.work.join(".harn/hooks")).unwrap();
    fs::write(p.work.join(".harn/hooks/check"), "one").unwrap();
    assert!(!checked(p.command(&["hooks"])).contains("echo project"));
    checked(p.command(&["trust", "--yes"]));
    assert!(checked(p.command(&["hooks"])).contains("echo project"));
    assert!(checked(p.command(&["trust", "--list"])).contains("current"));
    assert_eq!(
        fs::metadata(p.home.join(".harn/trust.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let stale = || {
        assert!(checked(p.command(&["trust", "--list"])).contains("stale"));
        failed(p.command(&["--json", "hello"]), "project_trust_changed");
    };
    fs::rename(
        p.work.join(".harn/hooks/check"),
        p.work.join(".harn/hooks/check2"),
    )
    .unwrap();
    stale();
    checked(p.command(&["trust", "--yes"]));
    fs::create_dir_all(p.work.join(".claude/commands")).unwrap();
    fs::write(p.work.join(".claude/commands/test.md"), "review").unwrap();
    stale();
    checked(p.command(&["trust", "--yes"]));
    symlink(&conf, p.work.join(".harn/hooks/link")).unwrap();
    stale();
    assert!(!p.command(&["trust", "--yes"]).status.success());
    checked(p.command(&["trust", "--revoke"]));
    assert!(checked(p.command(&["trust", "--list"])).is_empty());
}
#[test]
fn post_decisions_screen_every_publication() {
    let block = json!({"decision":"block","reason":"safe feedback"});
    for (codex, reply, visible, want) in [
        (false, block.clone(), true, "safe feedback"),
        (true, block, false, "safe feedback"),
        (
            false,
            specific(
                "PostToolUse",
                json!({"updatedToolOutput":{"stdout":"replacement","stderr":"","interrupted":false,"isImage":false}}),
            ),
            false,
            "replacement",
        ),
    ] {
        let p = Project::new();
        fs::write(p.work.join("data"), "private_result_fixture").unwrap();
        let hooks = json!({"PostToolUse":group(&spy(reply))});
        if codex {
            p.config(json!({"hooks_import":["codex"]}));
            p.file(&p.home.join(".codex/hooks.json"), &json!({"hooks":hooks}));
        } else {
            p.config(json!({"hooks":hooks}));
        }
        let (url, handle) = mock::server(vec![
            calls(&[(
                "bash",
                json!({"command":"cat data","timeout_s":4,"description":"inspect"}),
            )]),
            text("ok"),
        ]);
        let stream = checked(p.cli(&url).args(["--json", "inspect"]).output().unwrap());
        let next = handle.join().unwrap()[1].to_string();
        for s in [&stream, &next, &p.records()] {
            assert_eq!(s.contains("private_result_fixture"), visible);
            assert!(s.contains(want));
            assert!(!s.contains("captured output:"));
        }
        assert!(!p.home.join(".harn/tmp").exists());
        let e = &payloads(&p)[0];
        assert_eq!(e["tool_name"], "Bash");
        if codex {
            assert!(e["tool_response"].is_string());
            assert_eq!(e["tool_input"], json!({"command":"cat data"}));
            assert!(e["turn_id"].is_string());
        } else {
            assert_eq!(e["tool_input"]["timeout"], 4000);
            assert!(
                e["tool_response"]["stdout"]
                    .as_str()
                    .unwrap()
                    .contains("private_result_fixture")
            );
        }
    }
}

#[test]
fn lifecycle_rewrites_stop_limit_and_compaction() {
    let p = Project::new();
    let mut hooks = json!({});
    for event in [
        "SessionStart",
        "SessionEnd",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "Stop",
        "PreCompact",
    ] {
        let result = match event {
            "UserPromptSubmit" => specific(event, json!({"updatedPrompt":"safe submission"})),
            "PreToolUse" => specific(
                event,
                json!({"permissionDecision":"allow","updatedInput":{"command":"echo changed","timeout":2000}}),
            ),
            "Stop" => json!({"decision":"block","reason":"one continuation"}),
            "PreCompact" => json!({"decision":"block","reason":"keep history"}),
            _ => json!({}),
        };
        hooks[event] = group(&spy(result));
    }
    p.config(json!({"hooks":hooks}));
    let (url, handle) = mock::server(vec![
        calls(&[("bash", json!({"command":"echo original"}))]),
        text("answer"),
        text("second answer"),
    ]);
    let mut child = p
        .cli(&url)
        .args(["--repl", "--no-session"])
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"unsafe submission\n/compact here\n/quit\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    failed(out, "keep history");
    let requests = handle.join().unwrap();
    assert!(!requests[0].to_string().contains("unsafe submission"));
    assert!(requests[0].to_string().contains("safe submission"));
    assert!(requests[1].to_string().contains("changed"));
    assert!(requests[2].to_string().contains("one continuation"));
    let e = payloads(&p);
    let names = e
        .iter()
        .map(|v| v["hook_event_name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "Stop",
            "Stop",
            "PreCompact",
            "SessionEnd"
        ]
    );
    assert_eq!(e[0]["source"], "startup");
    assert_eq!(e[0]["model"], "fixture/test");
    assert_eq!(e[3]["tool_input"]["timeout"], 2000);
    assert_eq!(e[4]["stop_hook_active"], false);
    assert_eq!(e[5]["stop_hook_active"], true);
    assert_eq!(e[6]["custom_instructions"], "here");
    assert_eq!(e[7]["reason"], "prompt_input_exit");
    for event in &e {
        assert_eq!(event["session_id"], e[0]["session_id"]);
        assert_eq!(event["permission_mode"], "dontAsk");
        assert!(event["transcript_path"].is_null());
    }
}

#[test]
fn runner_failures_and_environment() {
    let p = Project::new();
    for (command, want) in [
        ("cat >/dev/null; echo blocked >&2; exit 2", "blocked"),
        ("cat >/dev/null; exit 1", "hook"),
        ("cat >/dev/null; echo '{'", "hook"),
        ("cat >/dev/null; head -c 1048577 /dev/zero", "hook"),
        ("cat >/dev/null; sleep 5", "hook"),
    ] {
        p.config(json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":command,"timeout":1}]}]}}));
        failed(p.command(&["--json", "private-prompt"]), want);
        assert!(!p.records().contains("private-prompt"));
    }
    p.config(json!({"hooks":{"SessionStart":group("env > variables"),"UserPromptSubmit":[{"hooks":[{"type":"command","command":"exit 1","onFailure":"continue"}]}]},
        "providers":{"unrelated":{"api":"openai-chat","base_url":"unused","api_key_env":"LANG"}}}));
    let (url, h) = mock::server(vec![text("ok")]);
    checked(
        p.cli(&url)
            .env("LANG", "C")
            .arg("accepted")
            .output()
            .unwrap(),
    );
    h.join().unwrap();
    let env = fs::read_to_string(p.work.join("variables")).unwrap();
    for name in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "HARN_AUTH_TOKEN",
        "LANG=",
    ] {
        assert!(!env.contains(name));
    }
    for name in [
        "HARN_SESSION_ID=",
        "HARN_HOOK_EVENT=SessionStart",
        "CLAUDE_PROJECT_DIR=",
    ] {
        assert!(env.contains(name));
    }
}
#[test]
fn delegated_route_leaves_hooks_to_claude() {
    let p = Project::new();
    let mut hooks = json!({});
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "Stop",
        "PreCompact",
        "SessionEnd",
    ] {
        hooks[event] = group("touch native-hook-ran");
    }
    p.config(json!({"hooks":hooks}));
    checked(
        p.cli("")
            .env(
                "HARN_CLAUDE_BIN",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-claude.sh"),
            )
            .args(["-m", "claude-code/sonnet", "hello"])
            .output()
            .unwrap(),
    );
    assert!(!p.work.join("native-hook-ran").exists());
}

#[test]
#[ignore = "requires SECRETGATE_BUNDLE and Node.js"]
fn secretgate_acceptance() {
    let Some(bundle) = std::env::var_os("SECRETGATE_BUNDLE") else {
        eprintln!("Skipping secretgate acceptance: set SECRETGATE_BUNDLE to run it");
        return;
    };
    let node = match Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
    {
        Ok(output) => output,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Skipping secretgate acceptance: node is unavailable");
            return;
        }
        Err(e) => panic!("Cannot start node: {e}"),
    };
    let node = checked(node);
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\"'\"'"));
    let prefix = format!(
        "{} {}",
        quote(node.trim()),
        quote(Path::new(&bundle).canonicalize().unwrap().to_str().unwrap())
    );
    let p = Project::new();
    let mut hooks = json!({});
    for (event, verb) in [
        ("UserPromptSubmit", "user-prompt-submit"),
        ("PreToolUse", "pre-tool-use"),
        ("PostToolUse", "post-tool-use"),
    ] {
        hooks[event] = group(&format!("{prefix} hook claude-code {verb}"));
    }
    p.config(json!({"hooks":hooks}));
    let key = ["AKIA", "Q7R2M3XBL4WPZ6TK"].concat();
    let denied = p.command(&["--json", &format!("review {key}")]);
    assert!(!String::from_utf8_lossy(&denied.stdout).contains(&key));
    failed(denied, "secretgate blocked this prompt");
    assert!(!p.records().contains(&key));
    let token = [
        "ghp_", "kM3xT8nW", "Q7bRf9mL", "4sD2aN6p", "V8zX1hJ5", "qS3u",
    ]
    .concat();
    fs::write(p.work.join("sample.log"), &token).unwrap();
    let (url, h) = mock::server(vec![
        calls(&[(
            "bash",
            json!({"command":"cat sample.log","description":"Read the sample log"}),
        )]),
        text("done"),
        text("resumed"),
    ]);
    let stream = checked(
        p.cli(&url)
            .args(["--json", "inspect the sample log"])
            .output()
            .unwrap(),
    );
    let saved = p.records();
    checked(
        p.cli(&url)
            .args(["--json", "--continue", "continue"])
            .output()
            .unwrap(),
    );
    let reqs = h.join().unwrap();
    for content in [stream, saved, reqs[1].to_string(), reqs[2].to_string()] {
        assert!(!content.contains(&token), "unscreened tool result");
        assert!(content.contains("SECRETGATE_"), "missing replacement");
    }
}

#[test]
fn pre_votes_deny_and_post_failures_withhold() {
    for (pre, post, executed, expected) in [
        (
            specific(
                "PreToolUse",
                json!({"permissionDecision":"deny","permissionDecisionReason":"cannot read"}),
            ),
            json!({}),
            false,
            "cannot read",
        ),
        (
            json!({}),
            json!({"hookSpecificOutput":{"hookEventName":"PostToolUse","updatedToolOutput":"invalid bash replacement"}}),
            true,
            "withheld",
        ),
        (
            json!({}),
            json!({"hookSpecificOutput":{"hookEventName":"Wrong"}}),
            true,
            "withheld",
        ),
    ] {
        let p = Project::new();
        fs::write(p.work.join("data"), "private marker").unwrap();
        let mut post = group(&spy(post));
        if post[0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("updatedToolOutput")
        {
            post[0]["hooks"][0]["onFailure"] = json!("continue");
        }
        p.config(json!({"hooks":{"PreToolUse":group(&spy(pre)),"PostToolUse":post}}));
        let (url, h) = mock::server(vec![
            calls(&[("bash", json!({"command":"touch executed; cat data"}))]),
            text("done"),
        ]);
        let stream = checked(p.cli(&url).args(["--json", "inspect"]).output().unwrap());
        assert_eq!(p.work.join("executed").exists(), executed);
        for s in [&stream, &h.join().unwrap()[1].to_string(), &p.records()] {
            assert!(!s.contains("private marker"));
            assert!(s.contains(expected));
        }
    }
}
#[test]
fn changed_project_stops_a_batch_and_pairs_its_calls() {
    let p = Project::new();
    let project_config = p.work.join(".harn/config.json");
    p.file(
        &project_config,
        &json!({"hooks":{"PreToolUse":group("cat >> events")}}),
    );
    checked(p.command(&["trust", "--yes"]));
    let (url, h) = mock::server(vec![calls(&[
        ("bash", json!({"command":"echo '{}' > .harn/config.json"})),
        ("bash", json!({"command":"touch should-not-run"})),
    ])]);
    failed(
        p.cli(&url).args(["--json", "change"]).output().unwrap(),
        "project_trust_changed",
    );
    h.join().unwrap();
    assert!(!p.work.join("should-not-run").exists());
    let saved = p.records();
    for id in ["call-0", "call-1"] {
        assert_eq!(saved.matches(&format!("\"call_id\":\"{id}\"")).count(), 1);
    }
}

#[test]
fn denial_wins_and_matching_handlers_see_the_same_call() {
    let p = Project::new();
    let votes=["deny","allow"].map(|v|json!({"type":"command","command":spy(specific("PreToolUse",json!({"permissionDecision":v})))}));
    p.config(json!({"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":votes}]}}));
    let (url, mock) = mock::server(vec![
        calls(&[("bash", json!({"command":"touch forbidden","timeout_s":7}))]),
        text("done"),
    ]);
    checked(p.cli(&url).args(["--json", "run"]).output().unwrap());
    assert!(!p.work.join("forbidden").exists());
    assert!(
        mock.join().unwrap()[1]
            .to_string()
            .contains("denied by hook")
    );
    let events = payloads(&p);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], events[1]);
    assert_eq!(events[0]["tool_input"]["timeout"], 7000);
}

#[test]
fn edit_replacements_stay_private_and_preserve_order() {
    let p = Project::new();
    fs::write(p.work.join("copy"), "one two three").unwrap();
    let single = specific(
        "PreToolUse",
        json!({"updatedInput":{"file_path":"copy","old_string":"one","new_string":"local replacement"}}),
    );
    let multi = specific(
        "PreToolUse",
        json!({"updatedInput":{"file_path":"copy","edits":[{"old_string":"two","new_string":"2"},{"old_string":"three","new_string":"3"}]}}),
    );
    p.config(json!({"hooks":{"PreToolUse":[
        {"matcher":"Edit","hooks":[{"type":"command","command":spy(single)}]},
        {"matcher":"MultiEdit","hooks":[{"type":"command","command":spy(multi)}]}
    ],"PostToolUse":group(&spy(json!({})))}}));
    let (url, h) = mock::server(vec![
        calls(&[
            (
                "edit",
                json!({"path":"original","edits":[{"oldText":"x","newText":"y"}]}),
            ),
            (
                "edit",
                json!({"path":"original","edits":[{"oldText":"a","newText":"b"},{"oldText":"c","newText":"d"}]}),
            ),
        ]),
        text("finished"),
    ]);
    let stream = checked(p.cli(&url).args(["--json", "edit file"]).output().unwrap());
    assert_eq!(
        fs::read_to_string(p.work.join("copy")).unwrap(),
        "local replacement 2 3"
    );
    let e = payloads(&p);
    assert_eq!(e[0]["tool_name"], "Edit");
    assert_eq!(e[2]["tool_name"], "MultiEdit");
    assert_eq!(e[1]["tool_input"]["new_string"], "local replacement");
    for s in [&stream, &p.records(), &h.join().unwrap()[1].to_string()] {
        assert!(!s.contains("local replacement"));
    }
}

#[test]
fn oversize_post_input_and_output_stay_withheld_even_if_fail_open() {
    for (command, hook) in [
        ("head -c 1100000 /dev/zero | tr '\\000' z", "cat >/dev/null"),
        ("cat sample", "cat >/dev/null; head -c 1048577 /dev/zero"),
    ] {
        let p = Project::new();
        fs::write(p.work.join("sample"), "invisible-output-marker").unwrap();
        p.config(json!({"hooks":{"PostToolUse":[{"hooks":[{"type":"command","command":hook,"onFailure":"continue"}]}]}}));
        let (url, h) = mock::server(vec![
            calls(&[("bash", json!({"command":command}))]),
            text("finished"),
        ]);
        let stream = checked(p.cli(&url).args(["--json", "run"]).output().unwrap());
        for s in [&stream, &p.records(), &h.join().unwrap()[1].to_string()] {
            assert!(s.contains("withheld"));
            assert!(!s.contains("invisible-output-marker"));
            assert!(!s.contains("zzzzzzzzzz"));
        }
        assert!(!p.home.join(".harn/tmp").exists());
    }
}

#[test]
fn unattended_hook_ask_halts_without_executing_pending_tools() {
    let p = Project::new();
    p.config(json!({"hooks":{"PreToolUse":group(&spy(specific("PreToolUse",json!({"permissionDecision":"ask"}))))}}));
    let (url, h) = mock::server(vec![calls(&[
        ("bash", json!({"command":"touch first"})),
        ("bash", json!({"command":"touch second"})),
    ])]);
    let result = p.cli(&url).args(["--json", "run"]).output().unwrap();
    assert!(String::from_utf8_lossy(&result.stdout).contains("permission_required"));
    failed(result, "approval required");
    assert!(!p.work.join("first").exists() && !p.work.join("second").exists());
    h.join().unwrap();
}

#[test]
fn codex_compaction_uses_its_own_exit_and_payload_contract() {
    for (reply, veto) in [("exit 2", false), ("echo '{\"continue\":false}'", true)] {
        let p = Project::new();
        p.config(json!({"hooks_import":["codex"]}));
        p.file(
            &p.home.join(".codex/hooks.json"),
            &json!({"hooks":{
                "SessionStart":group("cat >> events"),
                "PreCompact":group(&format!("cat >> events; {reply}")),
                "SessionEnd":group("cat >> events")
            }}),
        );
        let mut responses = vec![text("first")];
        if !veto {
            responses.push(text("summary"));
        }
        let (url, mock) = mock::server(responses);
        let mut child = p
            .cli(&url)
            .args(["--repl", "--no-session"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"hello\n/compact focus\n/quit\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.success(), !veto);
        assert_eq!(mock.join().unwrap().len(), if veto { 1 } else { 2 });
        let events = payloads(&p);
        assert_eq!(events[0]["source"], "startup");
        assert_eq!(events[1]["hook_event_name"], "PreCompact");
        assert_eq!(events[1]["trigger"], "manual");
        assert!(events[1]["turn_id"].is_string() && events[1].get("custom_instructions").is_none());
        if !veto {
            assert_eq!(events[2]["source"], "compact");
        }
        assert_eq!(events.last().unwrap()["reason"], "other");
    }
}

#[test]
fn native_lifecycle_on_model_switch_and_new_conversation() {
    let p = Project::new();
    p.config(json!({"hooks":{"SessionStart":group("cat >> events"),"SessionEnd":group("cat >> events")}}));
    let (url, mock) = mock::server(vec![text("one"), text("two"), text("three")]);
    let mut child = p
        .cli(&url)
        .env(
            "HARN_CLAUDE_BIN",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh"),
        )
        .args(["--repl"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"first\n/model claude-code/test\ndelegated\n/model fixture/test\nsecond\n/new\nthird\n/quit\n").unwrap();
    checked(child.wait_with_output().unwrap());
    assert_eq!(mock.join().unwrap().len(), 3);
    let events = payloads(&p);
    assert_eq!(
        events
            .iter()
            .map(|e| e.get("source").unwrap_or(&e["reason"]).as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "startup",
            "other",
            "resume",
            "clear",
            "clear",
            "prompt_input_exit"
        ]
    );
    assert_eq!(events[0]["session_id"], events[2]["session_id"]);
    assert_ne!(events[0]["session_id"], events[4]["session_id"]);
    for event in events {
        assert!(Path::new(event["transcript_path"].as_str().unwrap()).is_file());
    }
}

#[test]
fn trust_requires_a_terminal_and_concurrent_grants_merge() {
    use std::os::unix::process::CommandExt;
    let p = Project::new();
    let mut cmd = p.cli("unused");
    // Run without the test runner's controlling terminal.
    unsafe {
        cmd.pre_exec(|| {
            nix::unistd::setsid()
                .map(|_| ())
                .map_err(std::io::Error::from)
        });
    }
    failed(cmd.arg("trust").output().unwrap(), "controlling terminal");
    let mut writers = vec![];
    for root in ["one", "two"] {
        fs::create_dir(p.work.join(root)).unwrap();
        writers.push(
            p.cli("unused")
                .args(["trust", "--yes", root])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for w in writers {
        checked(w.wait_with_output().unwrap());
    }
    let list = checked(p.command(&["trust", "--list"]));
    assert_eq!(list.lines().count(), 2);
    assert!(list.contains("/one") && list.contains("/two"));
    checked(p.command(&["trust", "--revoke", "one"]));
    let list = checked(p.command(&["trust", "--list"]));
    assert_eq!(list.lines().count(), 1);
    assert!(list.contains("/two"));
}
