use harn::{
    agent::Agent,
    config::Config,
    message::{Block, Message, Role, StopReason, Usage},
    pricing::Prices,
    provider::{Event, Provider, ProviderError, Request, openai_chat::OpenAiChat},
    session::Session,
    tools::default_tools,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
};
#[path = "support/sse.rs"]
mod mock;

struct Fake<F>(RefCell<F>);
impl<F: FnMut(&Request) -> Result<Message, ProviderError>> Provider for Fake<F> {
    fn stream(
        &self,
        req: &Request,
        _: &mut dyn FnMut(&Event),
        _: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        (self.0.borrow_mut())(req)
    }
}
fn reply(block: Block) -> Message {
    let stop = if matches!(block, Block::ToolCall { .. }) {
        StopReason::ToolUse
    } else {
        StopReason::Stop
    };
    let mut m = Message::new(Role::Assistant, vec![block]);
    m.stop_reason = Some(stop);
    m.usage = Some(Usage {
        input: 80,
        cache_read: 20,
        output: 10,
        cache_write: 0,
    });
    m
}
fn done() -> Message {
    reply(Block::Text {
        text: "done".into(),
    })
}
fn bash(id: &str, cmd: &str) -> Message {
    reply(Block::ToolCall {
        id: id.into(),
        name: "bash".into(),
        arguments: json!({"command":cmd,"description":"Run test command","timeout_s":10}),
    })
}
fn context(req: &Request) -> PathBuf {
    let path = req
        .system
        .split_once("Your editable context file is at ")
        .unwrap()
        .1
        .split_once(". It contains")
        .unwrap()
        .0;
    path.into()
}
fn snapshot(path: &Path) -> Vec<Message> {
    let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    serde_json::from_value(doc["messages"].clone()).unwrap()
}
fn agent(dir: &Path, f: impl FnMut(&Request) -> Result<Message, ProviderError> + 'static) -> Agent {
    let mut a = Agent::new(
        Box::new(Fake(RefCell::new(f))),
        "test/model".parse().unwrap(),
        default_tools(),
        dir.into(),
    );
    a.tool_ctx.spool_dir = dir.join("spool");
    a
}
fn history(req: &Request) -> String {
    serde_json::to_string(&req.messages).unwrap()
}
fn error(msg: &str) -> ProviderError {
    let mut e = ProviderError::new("request rejected");
    e.status = Some(400);
    e.body = Some(msg.into());
    e
}
#[test]
fn edit_keeps_current_tool_exchange_and_survives_resume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let mut turn = 0;
    let mut a = agent(dir.path(), move |req| {
        turn += 1;
        let p = context(req);
        assert!(p.ends_with("abcd.context.json"));
        assert_eq!(snapshot(&p), req.messages);
        match turn {
            1 => Ok(bash("a", "printf first")),
            2 => {
                assert!(history(req).contains("[harn] turn 1"));
                Ok(bash(
                    "b",
                    &format!(
                        "printf '%s' '{{\"messages\":[{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"summary\"}}]}}]}}' > '{}'",
                        p.display()
                    ),
                ))
            }
            3 => {
                let text = history(req);
                assert!(text.contains("loaded your edited context (4 -> 1 messages)"));
                assert!(!text.contains("old goal"));
                assert!(text.contains("summary"));
                assert!(text.contains(
                    "[harn] turn 2 | context 110 tokens | total in 200 (cached 40) out 20"
                ));
                assert!(
                    matches!(&req.messages[2].content[0],Block::ToolResult{call_id,..} if call_id=="b")
                );
                Ok(done())
            }
            _ => panic!(),
        }
    });
    a.resume(Session::open(&path).unwrap()).unwrap();
    a.set_freehand(true).unwrap();
    a.prompt("old goal", &mut |_| {}).unwrap();
    let expected = a.messages.clone();
    assert_eq!(
        snapshot(&path.with_file_name("abcd.context.json")),
        expected
    );
    drop(a);
    let s = Session::open(path).unwrap();
    assert_eq!(s.load().unwrap().1, expected);
    assert_eq!(s.usage().unwrap().len(), 3);
}

#[test]
fn invalid_edit_reports_reason_and_preserves_history() {
    for (edit, reason) in [
        ("!", "expected value"),
        (
            r#"{"messages":[{"role":"user","content":[{"type":"unknown"}]}]}"#,
            "unknown variant",
        ),
        (
            r#"{"messages":[{"role":"user","content":[{"type":"tool_result","call_id":"x","content":"","is_error":false}]}]}"#,
            "tool",
        ),
        (
            r#"{"messages":[{"role":"assistant","content":[{"type":"tool_call","id":"x","name":"bash","arguments":{}}]}]}"#,
            "tool",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut a = agent(dir.path(), move |req| {
            let path = context(req);
            if req.messages.len() == 1 {
                fs::write(path, edit).unwrap();
                return Ok(bash("a", "true"));
            }
            let h = history(req);
            assert!(
                h.contains("original goal")
                    && h.contains("ignored invalid context edit")
                    && h.contains(reason),
                "{h}"
            );
            Ok(done())
        });
        a.set_freehand(true).unwrap();
        a.prompt("original goal", &mut |_| {}).unwrap();
    }
}

#[test]
fn history_rejection_retries_once_and_unrelated_400_is_propagated() {
    for diagnostic in ["invalid messages[0].content", "invalid reasoning effort"] {
        let dir = tempfile::tempdir().unwrap();
        let count = Rc::new(RefCell::new(0));
        let calls = count.clone();
        let mut a = agent(dir.path(), move |req| {
            let mut n = calls.borrow_mut();
            *n += 1;
            match *n {
                1 => {
                    fs::write(context(req), r#"{"messages":[]}"#).unwrap();
                    Ok(bash("a", "echo kept"))
                }
                2 => {
                    assert!(!history(req).contains("original goal"));
                    Err(error(diagnostic))
                }
                3 => {
                    let h = history(req);
                    assert!(
                        h.contains("original goal")
                            && h.contains("restored the previous history")
                            && h.contains("kept")
                    );
                    Err(error(diagnostic))
                }
                _ => panic!("retried more than once"),
            }
        });
        a.set_freehand(true).unwrap();
        assert!(a.prompt("original goal", &mut |_| {}).is_err());
        assert_eq!(
            *count.borrow(),
            if diagnostic.starts_with("invalid messages") {
                3
            } else {
                2
            }
        );
    }
}

#[test]
fn compacts_once_above_catalog_window_or_on_provider_overflow() {
    for (window, overflow, compacts) in [
        (Some(100_000), false, false),
        (Some(2000), false, true),
        (None, true, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let cache = json!({"source":"catalogs","fetched_at":0,"models":{"test/model":{"window":window,"rates":{"input":1,"output":1},"source":"fixture"}}});
        fs::write(dir.path().join("prices.json"), cache.to_string()).unwrap();
        let counts = Rc::new(RefCell::new((0, 0)));
        let called = counts.clone();
        let mut a = agent(dir.path(), move |req| {
            let mut n = called.borrow_mut();
            if req.tools.is_empty() {
                n.1 += 1;
                assert!(history(req).contains("handoff"));
                return Ok(done());
            }
            n.0 += 1;
            if overflow && n.0 == 1 {
                return Err(error("context_length_exceeded"));
            }
            if compacts {
                assert!(history(req).contains("compacted context at the model window limit"));
            }
            Ok(done())
        });
        let mut config = Config::default();
        config.pricing.fetch = Some(false);
        a.meter.prices = Prices::new(&config, dir.path().into());
        a.set_freehand(true).unwrap();
        a.prompt("sample ".repeat(2000), &mut |_| {}).unwrap();
        assert_eq!(
            *counts.borrow(),
            (if overflow { 2 } else { 1 }, usize::from(compacts))
        );
    }
}

#[test]
fn automatic_compaction_keeps_the_request_word_for_word() {
    let dir = tempfile::tempdir().unwrap();
    let sent = Rc::new(RefCell::new(Vec::new()));
    let seen = sent.clone();
    let mut a = agent(dir.path(), move |req| {
        let mut sent = seen.borrow_mut();
        sent.push(history(req));
        // The second and third prompts do not fit, whatever came before.
        let turns = sent.iter().filter(|h| !h.contains("handoff")).count();
        match req.tools.is_empty() || !matches!(turns, 2 | 4) {
            true => Ok(done()),
            false => Err(error("context_length_exceeded")),
        }
    });
    a.set_freehand(true).unwrap();
    a.prompt("sample ".repeat(20_000), &mut |_| {}).unwrap();
    let request = "Rename only foo, and leave bar alone.";
    a.prompt(request, &mut |_| {}).unwrap();
    // It reads like a note of harn, and is still the request.
    let last = "[harn] is my tool: now rename bar too.";
    a.prompt(last, &mut |_| {}).unwrap();
    let sent = sent.borrow();
    for (at, request) in [(2, request), (5, last)] {
        assert!(
            sent[at].contains(&format!("not finished yet:\\n{request}")),
            "{}",
            sent[at]
        );
        let compacted = format!(
            "compacted context at the model window limit. The user's current request, word for word:\\n{request}"
        );
        assert!(sent[at + 1].contains(&compacted), "{}", sent[at + 1]);
        assert_eq!(sent[at + 1].matches(request).count(), 1);
    }
}

#[test]
fn wire_prefix_and_default_mode_roundtrip() {
    let tool = |id| {
        vec![
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"bash","arguments":"{\"command\":\"shopt -q login_shell\",\"description\":\"Check login shell\"}"}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":125,"completion_tokens":12}}),
            json!("[DONE]"),
        ]
    };
    let end = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let (url, server) = mock::server(vec![tool("a"), tool("b"), end.clone(), end]);
    let dir = tempfile::tempdir().unwrap();
    let m = "test/model".parse().unwrap();
    let mut a = Agent::new(
        Box::new(OpenAiChat::new(m, url, None)),
        "test/model".parse().unwrap(),
        default_tools(),
        dir.path().into(),
    );
    a.tool_ctx.spool_dir = dir.path().join("spool");
    a.set_freehand(true).unwrap();
    a.prompt("hello", &mut |_| {}).unwrap();
    a.set_freehand(false).unwrap();
    a.prompt("default again", &mut |_| {}).unwrap();
    let requests = server.join().unwrap();
    let first = &requests[0];
    assert_eq!(first["tools"].as_array().unwrap().len(), 1);
    let t = &first["tools"][0]["function"];
    assert_eq!(t["name"], "bash");
    for term in [
        "bash -lc",
        "stdout+stderr",
        "timeout_s",
        "process group",
        "nohup CMD > LOG 2>&1 &",
    ] {
        assert!(t["description"].as_str().unwrap().contains(term));
    }
    let system = first["messages"][0]["content"].as_str().unwrap();
    let path = system
        .split_once("Your editable context file is at ")
        .unwrap()
        .1
        .split_once(". It contains")
        .unwrap()
        .0;
    assert!(!Path::new(path).parent().unwrap().exists());
    for pair in requests[..3].windows(2) {
        let before = serde_json::to_string(&pair[0]["messages"]).unwrap();
        let after = serde_json::to_string(&pair[1]["messages"]).unwrap();
        assert!(after.starts_with(before.strip_suffix(']').unwrap()));
        assert!(
            pair[1]["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap()
                .starts_with("[harn] turn ")
        );
        assert!(after.contains("[exit 0"));
    }
    assert_eq!(requests[3]["tools"].as_array().unwrap().len(), 4);
    assert!(
        requests[3]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .starts_with(harn::context::PROMPT)
    );
}

#[test]
fn no_session_private_directory_and_detached_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = agent(dir.path(), |req| {
        let p = context(req);
        assert_eq!(
            p.parent().unwrap().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
        if req.messages.len() == 1 {
            Ok(bash(
                "a",
                "nohup sh -c 'sleep 0.1; echo finished' > detached.log 2>&1 &",
            ))
        } else {
            Ok(done())
        }
    });
    a.set_freehand(true).unwrap();
    a.prompt("run", &mut |_| {}).unwrap();
    for _ in 0..50 {
        if fs::read_to_string(dir.path().join("detached.log")).unwrap_or_default() == "finished\n" {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("detached job did not finish");
}

fn cli(home: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_harn"));
    cmd.current_dir(home)
        .env("HOME", home)
        .env("HARN_HOME", home)
        .env_remove("HARN_MODE")
        .env("HARN_HISTORY", "0")
        .env("HARN_OFFLINE", "1")
        .env_remove("HARN_FORCE_REPL")
        .env_remove("HARN_SANDBOX");
    cmd
}

#[test]
fn cli_mode_precedence_and_repl_switch() {
    use std::{io::Write, process::Stdio};
    for (flag, env, expected) in [
        (false, None, 1),
        (false, Some("default"), 4),
        (true, Some("default"), 1),
    ] {
        let home = tempfile::tempdir().unwrap();
        let reply = vec![
            json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ];
        let (url, server) = mock::server(vec![reply.clone(), reply.clone(), reply]);
        let config = json!({"mode":"freehand","default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
        fs::write(home.path().join("config.json"), config.to_string()).unwrap();
        let mut cmd = cli(home.path());
        if let Some(mode) = env {
            cmd.env("HARN_MODE", mode);
        }
        if flag {
            cmd.arg("--freehand");
        }
        let mut child = cmd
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
            .write_all(b"first\n/mode default\nsecond\n/mode freehand\nthird\n/quit\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let req = server.join().unwrap();
        for (r, tools) in req.iter().zip([expected, 4, 1]) {
            assert_eq!(r["tools"].as_array().unwrap().len(), tools);
            assert_eq!(
                r["messages"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("editable context file"),
                tools == 1
            );
        }
    }
}

#[test]
fn delegated_route_notes_mode_once() {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir().unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let mut child = cli(home.path())
        .env("HARN_CLAUDE_BIN", bin)
        .args([
            "--freehand",
            "--repl",
            "--no-session",
            "-m",
            "claude-code/sonnet",
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"first\nsecond\n/quit\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert_eq!(err.matches("Ignoring freehand mode").count(), 1);
    assert_eq!(
        fs::read_to_string(home.path().join("prompt.txt")).unwrap(),
        "second"
    );
}

#[test]
fn resumed_pending_edit_can_revert_and_keep_new_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let mut a = agent(dir.path(), |req| {
        if req.messages.len() == 1 {
            fs::write(context(req), r#"{"messages":[]}"#).unwrap();
            Ok(bash("a", "true"))
        } else {
            Err(error("invalid reasoning effort"))
        }
    });
    a.resume(Session::open(&path).unwrap()).unwrap();
    a.set_freehand(true).unwrap();
    assert!(a.prompt("original", &mut |_| {}).is_err());
    drop(a);
    let mut calls = 0;
    let mut b = agent(dir.path(), move |req| {
        calls += 1;
        if calls == 1 {
            assert!(!history(req).contains("original"));
            return Err(error("invalid messages[0]"));
        }
        let h = history(req);
        assert!(
            h.contains("original")
                && h.contains("new prompt")
                && h.contains("restored the previous history")
        );
        Ok(done())
    });
    b.resume(Session::open(&path).unwrap()).unwrap();
    b.set_freehand(true).unwrap();
    b.prompt("new prompt", &mut |_| {}).unwrap();
    assert_eq!(b.session.as_ref().unwrap().load().unwrap().1, b.messages);
}

#[test]
fn edited_persistent_file_is_loaded_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let mut a = agent(dir.path(), |_| Ok(done()));
    a.resume(Session::open(&path).unwrap()).unwrap();
    a.set_freehand(true).unwrap();
    a.prompt("old contents", &mut |_| {}).unwrap();
    drop(a);
    fs::write(
        path.with_file_name("abcd.context.json"),
        r#"{"messages":[]}"#,
    )
    .unwrap();
    let mut b = agent(dir.path(), |req| {
        assert!(!history(req).contains("old contents"));
        assert!(
            history(req).contains("new prompt")
                && history(req).contains("loaded your edited context (3 -> 0 messages)")
        );
        Ok(done())
    });
    b.resume(Session::open(path).unwrap()).unwrap();
    b.set_freehand(true).unwrap();
    b.prompt("new prompt", &mut |_| {}).unwrap();
}

#[test]
fn sandbox_edits_working_copy_and_updates_persistent_context() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let mut a = agent(dir.path(), |req| {
        let p = context(req);
        if req.messages.len() == 1 {
            assert_ne!(
                p.parent().unwrap(),
                Path::new(
                    req.system
                        .split_once("cwd: ")
                        .unwrap()
                        .1
                        .lines()
                        .next()
                        .unwrap()
                )
            );
            Ok(bash(
                "a",
                &format!("printf '%s' '{{\"messages\":[]}}' > '{}'", p.display()),
            ))
        } else {
            assert!(history(req).contains("loaded your edited context (1 -> 0 messages)"));
            Ok(done())
        }
    });
    a.tool_ctx.sandbox = Some(
        harn::sandbox::Policy::workspace(
            dir.path(),
            &a.tool_ctx.spool_dir,
            false,
            env!("CARGO_BIN_EXE_harn").into(),
        )
        .unwrap(),
    );
    a.resume(Session::open(&path).unwrap()).unwrap();
    a.set_freehand(true).unwrap();
    a.prompt("old task", &mut |_| {}).unwrap();
    assert_eq!(
        snapshot(&path.with_file_name("abcd.context.json")),
        a.messages
    );
}

#[test]
fn anthropic_wire_prefix_in_freehand() {
    use harn::provider::anthropic::Anthropic;
    let (url, server) = mock::server(vec![
        vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":100}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"a","name":"bash","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"true\",\"description\":\"Check shell\"}"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ],
        vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":100}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"done"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
            json!({"type":"message_stop"}),
        ],
    ]);
    let dir = tempfile::tempdir().unwrap();
    let m = "anthropic/test"
        .parse::<harn::provider::ModelRef>()
        .unwrap();
    let mut a = Agent::new(
        Box::new(Anthropic::new(m.clone(), url, "test")),
        m,
        default_tools(),
        dir.path().into(),
    );
    a.tool_ctx.spool_dir = dir.path().join("spool");
    a.set_freehand(true).unwrap();
    a.prompt("test cache", &mut |_| {}).unwrap();
    let req = server.join().unwrap();
    assert_eq!(req[0]["cache_control"]["type"], "ephemeral");
    let prefix = req[0]["messages"].to_string();
    assert!(
        req[1]["messages"]
            .to_string()
            .starts_with(prefix.strip_suffix(']').unwrap())
    );
    assert_eq!(req[0]["system"], req[1]["system"]);
}

#[test]
fn repeated_overflow_stops_after_one_summary() {
    let dir = tempfile::tempdir().unwrap();
    let counts = Rc::new(RefCell::new((0, 0)));
    let seen = counts.clone();
    let mut a = agent(dir.path(), move |req| {
        let mut n = seen.borrow_mut();
        if req.tools.is_empty() {
            n.1 += 1;
            Ok(done())
        } else {
            n.0 += 1;
            Err(error("prompt is too long"))
        }
    });
    a.set_freehand(true).unwrap();
    assert!(a.prompt("test", &mut |_| {}).is_err());
    assert_eq!(*counts.borrow(), (2, 1));
}

#[test]
fn default_is_freehand_and_resume_restores_the_recorded_mode() {
    let home = tempfile::tempdir().unwrap();
    let reply = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let runs: [(&[&str], usize); 5] = [
        (&[], 1),
        (&["--mode", "tools"], 4),
        (&["-c"], 4),
        (&["-c", "--freehand"], 1),
        (&["-c"], 1),
    ];
    let (url, server) = mock::server(vec![reply; runs.len()]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    for (args, _) in runs {
        let out = cli(home.path())
            .args(args)
            .arg("hello")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
    let requests = server.join().unwrap();
    for (request, (args, tools)) in requests.iter().zip(runs) {
        assert_eq!(
            request["tools"].as_array().unwrap().len(),
            tools,
            "{args:?}"
        );
    }
    let out = cli(home.path())
        .args(["--freehand", "--tools", "read", "hello"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("freehand mode requires bash"));
}

#[test]
fn freehand_keeps_user_prompt_customization() {
    let home = tempfile::tempdir().unwrap();
    let reply = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let (url, server) = mock::server(vec![reply.clone(), reply]);
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    fs::write(home.path().join("APPEND_SYSTEM.md"), "Appendix marker.").unwrap();
    for _ in 0..2 {
        let out = cli(home.path())
            .args(["--no-session", "hello"])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        fs::write(home.path().join("SYSTEM.md"), "Replacement base.").unwrap();
    }
    let requests = server.join().unwrap();
    let system = |i: usize| {
        requests[i]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(system(0).contains("editable context file") && system(0).contains("Appendix marker."));
    assert!(system(1).starts_with("Replacement base.\n\nAppendix marker.\n<skills>"));
}

#[test]
fn invalid_tool_call_reply_is_still_metered() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let mut a = agent(dir.path(), |_| Ok(bash("", "true")));
    a.resume(Session::open(&path).unwrap()).unwrap();
    let err = a.prompt("go", &mut |_| {}).unwrap_err();
    assert!(err.to_string().contains("invalid tool call"), "{err}");
    let transcript = fs::read_to_string(&path).unwrap();
    assert_eq!(
        transcript.matches(r#""type":"usage""#).count(),
        1,
        "{transcript}"
    );
}

#[test]
fn prompt_attaches_images_and_rejects_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("shot.png"), b"png").unwrap();
    fs::write(dir.path().join("huge.jpg"), vec![0; 4 << 20]).unwrap();
    let mut a = agent(dir.path(), |req| {
        assert_eq!(
            req.messages[0].content[1..],
            [Block::Image {
                media_type: "image/png".into(),
                data: "cG5n".into(),
            }]
        );
        Ok(done())
    });
    a.set_freehand(true).unwrap();
    a.prompt("look at @shot.png, not @missing.png", &mut |_| {})
        .unwrap();
    let err = a.prompt("and @huge.jpg", &mut |_| {}).unwrap_err();
    assert!(err.to_string().contains("larger than 3.75 MiB"), "{err}");
}

#[test]
fn chat_tool_calls_with_stop_finish_reason_still_run() {
    let call = vec![
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"bash","arguments":"{\"command\":\"echo ran\",\"description\":\"Echo\"}"}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let end = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let (url, server) = mock::server(vec![call, end]);
    let dir = tempfile::tempdir().unwrap();
    let mut a = Agent::new(
        Box::new(OpenAiChat::new("test/model".parse().unwrap(), url, None)),
        "test/model".parse().unwrap(),
        default_tools(),
        dir.path().into(),
    );
    a.tool_ctx.spool_dir = dir.path().join("spool");
    a.set_freehand(true).unwrap();
    a.prompt("run it", &mut |_| {}).unwrap();
    let requests = server.join().unwrap();
    assert!(requests[1].to_string().contains("ran"));
}

#[test]
fn note_shows_window_share_budget_and_turns_left() {
    let dir = tempfile::tempdir().unwrap();
    let cache = json!({"source":"catalogs","fetched_at":0,"models":{"test/model":{"window":100_000,"rates":{"input":1,"output":1},"source":"fixture"}}});
    fs::write(dir.path().join("prices.json"), cache.to_string()).unwrap();
    let mut turn = 0;
    let mut a = agent(dir.path(), move |req| {
        turn += 1;
        if turn == 1 {
            return Ok(bash("a", "true"));
        }
        let text = history(req);
        assert!(text.contains("context 110 / 100000 tokens (0%)"), "{text}");
        assert!(text.contains("| budget ≈$1.00 of $1.00 left"), "{text}");
        assert!(text.contains("| 4 of 5 turns left"), "{text}");
        Ok(done())
    });
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    a.meter.prices = Prices::new(&config, dir.path().into());
    a.meter.max_cost_usd = Some(1.0);
    a.max_turns = 5;
    a.turn_limit_set = true;
    a.set_freehand(true).unwrap();
    a.prompt("go", &mut |_| {}).unwrap();
}

#[test]
fn typed_lines_reach_the_next_request_unless_a_prompt_hook_screens_them() {
    use std::sync::{Arc, Mutex};
    for screened in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let steer: Arc<Mutex<Vec<String>>> = Default::default();
        let queue = steer.clone();
        let seen = Rc::new(RefCell::new(String::new()));
        let last = seen.clone();
        let mut turn = 0;
        let mut a = agent(dir.path(), move |req| {
            turn += 1;
            if turn == 1 {
                queue.lock().unwrap().push("also check y".into());
                return Ok(bash("a", "true"));
            }
            *last.borrow_mut() = history(req);
            Ok(done())
        });
        a.steer = steer.clone();
        if screened {
            let hooks =
                json!({"UserPromptSubmit":[{"hooks":[{"type":"command","command":"true"}]}]});
            a.hooks = harn::hooks::Hooks::from_config(
                dir.path(),
                &serde_json::from_value(hooks).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(a.steerable(), !screened);
        a.set_freehand(true).unwrap();
        a.prompt("go", &mut |_| {}).unwrap();
        assert_eq!(
            seen.borrow()
                .contains("[user, while you work] also check y"),
            !screened
        );
        // Screened lines stay queued: the REPL returns them to the prompt.
        assert_eq!(steer.lock().unwrap().len(), usize::from(screened));
    }
}

#[test]
fn helper_costs_join_the_session_cost_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = agent(dir.path(), |_| Ok(done()));
    let file = dir.path().join("helpers.cost");
    a.meter.helpers_file = Some(file.clone());
    fs::write(&file, "0.5\nnot a cost\n-1\n0.25\n").unwrap();
    a.meter.collect_helpers();
    a.meter.collect_helpers();
    assert!(!file.exists());
    assert_eq!(a.meter.helpers_usd, 0.75);
    assert_eq!(a.meter.session_cost(), Some(0.75));
    // A helper that cannot price its work makes the whole session unknown.
    fs::write(&file, "0.5\nunknown\n").unwrap();
    a.meter.collect_helpers();
    assert_eq!(a.meter.session_cost(), None);
}

#[test]
fn helper_totals_survive_a_kill_and_a_resume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let open = || {
        let mut a = agent(dir.path(), |_| Ok(done()));
        a.meter.helpers_file = Some(dir.path().join("helpers.cost"));
        a.resume(Session::open(&path).unwrap()).unwrap();
        a
    };
    let mut a = open();
    // Each line replaces the last total of the same helper. `b` was killed.
    for lines in ["a 0.1\nb 0.2\n", "a 0.3\n"] {
        fs::write(dir.path().join("helpers.cost"), lines).unwrap();
        a.collect_helpers().unwrap();
    }
    assert_eq!(a.meter.session_cost(), Some(0.5));
    drop(a);
    let mut a = open();
    assert_eq!(a.meter.session_cost(), Some(0.5));
    fs::write(dir.path().join("helpers.cost"), "c unknown\n").unwrap();
    a.collect_helpers().unwrap();
    drop(a);
    assert_eq!(open().meter.session_cost(), None);
    // One record for each helper that reported: a, b, a again and c.
    let usage = Session::open(&path).unwrap().usage().unwrap();
    assert_eq!(usage.len(), 4);
    assert!(usage.iter().all(|turn| turn.is_helper()));
    // A helper that outlived the first run reports its whole total, not what it added.
    let mut a = open();
    fs::write(dir.path().join("helpers.cost"), "a 0.35\n").unwrap();
    a.collect_helpers().unwrap();
    assert!((a.meter.helpers_usd - 0.55).abs() < 1e-9);
}

#[test]
fn a_helper_gets_what_is_left_of_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut turn = 0;
    let mut a = agent(dir.path(), move |req| {
        turn += 1;
        match turn {
            1 => Ok(bash("a", "echo left=$HARN_MAX_COST")),
            _ => {
                let text = history(req);
                assert!(text.contains("left=0.99989"), "{text}");
                Ok(done())
            }
        }
    });
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    config.pricing.models.insert(
        "test/model".into(),
        serde_json::from_value(json!({"input":1,"output":1})).unwrap(),
    );
    a.meter.prices = Prices::new(&config, dir.path().into());
    a.meter.max_cost_usd = Some(1.0);
    a.tool_ctx.extra_env = vec![("HARN_MAX_COST".into(), "1".into())];
    a.set_freehand(true).unwrap();
    a.prompt("go", &mut |_| {}).unwrap();
}

#[test]
fn a_cancelled_answer_keeps_the_session_cost_known() {
    let dir = tempfile::tempdir().unwrap();
    let mut turn = 0;
    let mut a = agent(dir.path(), move |_| {
        turn += 1;
        let mut message = done();
        if turn == 2 {
            message.usage = None;
            message.stop_reason = Some(StopReason::Aborted);
        }
        Ok(message)
    });
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    config.pricing.models.insert(
        "test/model".into(),
        serde_json::from_value(json!({"input":1,"output":1})).unwrap(),
    );
    a.meter.prices = Prices::new(&config, dir.path().into());
    a.meter.max_cost_usd = Some(1.0);
    for prompt in ["one", "two", "three"] {
        let before = a.meter.session_cost().unwrap();
        a.prompt(prompt, &mut |_| {}).unwrap();
        assert!(a.meter.session_cost().unwrap() > before, "{prompt}");
    }
}

#[test]
fn a_helper_that_uses_up_the_budget_stops_the_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("helpers.cost");
    let requests = Rc::new(RefCell::new(0));
    let (count, costs) = (requests.clone(), file.clone());
    let mut a = agent(dir.path(), move |_| {
        *count.borrow_mut() += 1;
        if *count.borrow() == 1 {
            return Ok(bash("a", &format!("echo 1.5 > '{}'", costs.display())));
        }
        Ok(done())
    });
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    config.pricing.models.insert(
        "test/model".into(),
        serde_json::from_value(json!({"input":1,"output":1})).unwrap(),
    );
    a.meter.prices = Prices::new(&config, dir.path().into());
    a.meter.max_cost_usd = Some(1.0);
    a.meter.helpers_file = Some(file);
    a.set_freehand(true).unwrap();
    let e = a.prompt("go", &mut |_| {}).unwrap_err();
    assert!(e.to_string().contains("reached --max-cost"), "{e}");
    assert!(a.meter.budget_stopped);
    assert_eq!(*requests.borrow(), 1);
    // The helper's answer stays in the conversation.
    assert!(a.messages.iter().any(|m| matches!(
        &m.content[0],
        Block::ToolResult { call_id, is_error: false, .. } if call_id == "a"
    )));
}

fn chat_reply(text: &str) -> Vec<Value> {
    vec![
        json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":10}}),
        json!("[DONE]"),
    ]
}

fn chat_bash(command: &str) -> Vec<Value> {
    let args = json!({"command":command,"description":"Probe"}).to_string();
    vec![
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"bash","arguments":args}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":10}}),
        json!("[DONE]"),
    ]
}

fn mock_config(home: &Path, url: &str) {
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.join("config.json"), config.to_string()).unwrap();
}

fn system(request: &Value) -> String {
    request["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn project_notes_load_from_harn_home_and_are_capped() {
    let home = tempfile::tempdir().unwrap();
    let out = cli(home.path()).arg("notes").output().unwrap();
    assert!(out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    let path = PathBuf::from(stderr.trim().rsplit_once(" at ").unwrap().1);
    assert!(path.starts_with(home.path().join("notes")));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let long = format!("build with make\n{}\nTAIL_MARKER\n", "x".repeat(9000));
    fs::write(&path, long).unwrap();
    // A file in the repository never becomes notes.
    fs::write(home.path().join("NOTES.md"), "planted").unwrap();
    let (url, server) = mock::server(vec![chat_reply("done")]);
    mock_config(home.path(), &url);
    let out = cli(home.path())
        .args(["--no-session", "-q", "hi"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prompt = system(&server.join().unwrap()[0]);
    assert!(prompt.contains(&format!("Your project notes live at {}", path.display())));
    assert!(prompt.contains(&format!(
        "<project-notes path=\"{}\">\nbuild with make",
        path.display()
    )));
    assert!(prompt.contains("[harn] truncated at 8 KiB; shorten this file."));
    assert!(!prompt.contains("TAIL_MARKER"));
    assert!(!prompt.contains("planted"));
    let out = cli(home.path()).args(["notes", "rm"]).output().unwrap();
    assert!(out.status.success());
    assert!(!path.exists());
}

#[test]
fn a_resumed_session_keeps_the_prompt_it_started_with() {
    let home = tempfile::tempdir().unwrap();
    let out = cli(home.path()).arg("notes").output().unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    let path = PathBuf::from(stderr.trim().rsplit_once(" at ").unwrap().1);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    for before in ["", "build with make"] {
        let (url, server) = mock::server(vec![
            chat_reply("one"),
            chat_reply("two"),
            chat_reply("three"),
        ]);
        mock_config(home.path(), &url);
        for (notes, args) in [
            (before, &["-q", "hi"][..]),
            ("build with cargo", &["-q", "-c", "again"]),
            ("build with cargo", &["-q", "new session"]),
        ] {
            fs::write(&path, notes).unwrap();
            fs::write(
                home.path().join("APPEND_SYSTEM.md"),
                format!("rule: {notes}"),
            )
            .unwrap();
            let out = cli(home.path()).args(args).output().unwrap();
            assert!(out.status.success(), "{out:?}");
        }
        let prompts: Vec<_> = server.join().unwrap().iter().map(system).collect();
        assert_eq!(prompts[0].contains("build with make"), !before.is_empty());
        // The same bytes keep the provider's cache and Claude's thinking valid.
        assert_eq!(prompts[0], prompts[1]);
        assert!(prompts[2].contains("build with cargo"));
    }
}

#[test]
fn bash_can_start_helpers_up_to_two_levels_and_they_report_cost() {
    let home = tempfile::tempdir().unwrap();
    let probe = r#"printf 'depth=%s harn=%s model=%s file=%s' "$HARN_DEPTH" "${HARN:+set}" "$HARN_MODEL" "${HARN_COST_FILE:+set}"; printf ' home=%s' "${HARN_HOME:+set}""#;
    for (depth, helpers) in [(None, true), (Some("2"), false)] {
        let (url, server) = mock::server(vec![chat_bash(probe), chat_reply("done")]);
        // A loopback provider counts as local and free; price it explicitly.
        let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}},"pricing":{"models":{"mock/test":{"input":1,"output":1}}}});
        fs::write(home.path().join("config.json"), config.to_string()).unwrap();
        let cost = home.path().join("parent.cost");
        let mut cmd = cli(home.path());
        cmd.env_remove("HARN").env_remove("HARN_MODEL");
        if let Some(depth) = depth {
            cmd.env("HARN_DEPTH", depth)
                .env("HARN_COST_FILE", &cost)
                .env("HARN_MAX_COST", "5");
        } else {
            cmd.env_remove("HARN_DEPTH")
                .env_remove("HARN_COST_FILE")
                .env_remove("HARN_MAX_COST");
        }
        let out = cmd.args(["--no-session", "-q", "probe"]).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let requests = server.join().unwrap();
        assert_eq!(
            system(&requests[0]).contains("\"$HARN\" -q --no-session"),
            helpers
        );
        let result = requests[1].to_string();
        let want = if helpers {
            "depth=1 harn=set model=mock/test file=set home=set"
        } else {
            // No helper variables past the depth limit.
            "depth=3 harn= model= file= home="
        };
        assert!(result.contains(want), "{result}");
        if depth.is_some() {
            // The helper appended its own cost for its parent.
            // It says so after each turn, in case it is killed.
            let report = fs::read_to_string(&cost).unwrap();
            let totals: Vec<(&str, f64)> = report
                .lines()
                .map(|line| line.split_once(' ').unwrap())
                .map(|(name, total)| (name, total.parse().unwrap()))
                .collect();
            assert_eq!(totals.len(), 3);
            assert!(totals.iter().all(|(name, _)| *name == totals[0].0));
            assert!(totals[0].1 > 0.0 && totals[1].1 > totals[0].1);
            assert_eq!(totals[1].1, totals[2].1);
        }
    }
    let out = cli(home.path())
        .env("HARN_DEPTH", "3")
        .args(["--no-session", "-q", "x"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("helper depth limit reached"));
}

#[test]
fn clear_starts_a_new_conversation_off_a_terminal() {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir().unwrap();
    let (url, server) = mock::server(vec![chat_reply("one"), chat_reply("two")]);
    mock_config(home.path(), &url);
    let mut child = cli(home.path())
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
        .write_all(b"first prompt\n/clear\nsecond prompt\n/verbose\n/quit\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("New conversation"));
    assert!(stderr.contains("Display: verbose"));
    assert!(!stderr.contains("\x1b["));
    let requests = server.join().unwrap();
    assert!(!requests[1].to_string().contains("first prompt"));
    let bad = cli(home.path())
        .args(["config", "set", "display", "fancy"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("display must be clear or verbose"));
    let good = cli(home.path())
        .args(["config", "set", "display", "verbose"])
        .output()
        .unwrap();
    assert!(good.status.success());
}

#[test]
fn bash_drops_the_oldest_outputs_when_the_spools_are_full() {
    let call = vec![
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"bash","arguments":"{\"command\":\"printf still-%s runs\",\"description\":\"Print\"}"}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        json!("[DONE]"),
    ];
    let end = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let (url, server) = mock::server(vec![call, end]);
    let home = tempfile::tempdir().unwrap();
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let spools = home.path().join("tmp/earlier");
    fs::create_dir_all(&spools).unwrap();
    fs::write(spools.join("notes.txt"), "mine").unwrap();
    let hour = std::time::Duration::from_secs(3600);
    for n in 1..=11u32 {
        let file = fs::File::create(spools.join(format!("{n}.txt"))).unwrap();
        file.set_len(50 << 20).unwrap();
        file.set_modified(std::time::SystemTime::now() - hour * (12 - n))
            .unwrap();
    }
    let out = cli(home.path())
        .arg("run it")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let requests = server.join().unwrap();
    assert!(
        requests[1].to_string().contains("still-runs"),
        "{}",
        requests[1]["messages"]
    );
    let left = |n: u32| spools.join(format!("{n}.txt")).exists();
    assert!(!left(1) && !left(2) && left(3) && left(11));
    assert!(spools.join("notes.txt").exists());
}

#[test]
fn a_summary_request_fits_the_window_in_any_script() {
    let dir = tempfile::tempdir().unwrap();
    let cache = json!({"source":"catalogs","fetched_at":0,"models":{"test/model":{"window":2000,"rates":{"input":1,"output":1},"source":"fixture"}}});
    fs::write(dir.path().join("prices.json"), cache.to_string()).unwrap();
    let summaries = Rc::new(RefCell::new(0));
    let seen = summaries.clone();
    let mut a = agent(dir.path(), move |req| {
        if req.tools.is_empty() {
            *seen.borrow_mut() += 1;
            // Such scripts take about one token per character.
            let text = history(req);
            let wide = text.chars().filter(|c| !c.is_ascii()).count();
            let size = wide + (text.chars().count() - wide) / 4;
            assert!(size < 2000, "{size} tokens");
            assert!(text.contains("最初") && text.contains("最後"));
        }
        Ok(done())
    });
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    a.meter.prices = Prices::new(&config, dir.path().into());
    a.set_freehand(true).unwrap();
    let text = format!("最初{}最後", "漢字".repeat(3000));
    a.prompt(text, &mut |_| {}).unwrap();
    assert_eq!(*summaries.borrow(), 1);
}

#[test]
fn compact_works_on_a_conversation_the_server_refuses() {
    for freehand in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let sizes = Rc::new(RefCell::new(vec![]));
        let seen = sizes.clone();
        let mut a = agent(dir.path(), move |req| {
            if req.tools.is_empty() {
                let size = history(req).len();
                seen.borrow_mut().push(size);
                if size > 20_000 {
                    return Err(error("context_length_exceeded"));
                }
            }
            Ok(done())
        });
        a.set_freehand(freehand).unwrap();
        a.prompt("sample ".repeat(10_000), &mut |_| {}).unwrap();
        a.compact("", &mut |_| {}).unwrap();
        let left = serde_json::to_string(&a.messages).unwrap();
        assert!(!left.contains("sample"));
        assert_eq!(sizes.borrow().len(), 2, "{:?}", sizes.borrow());
    }
}

#[test]
fn a_context_file_that_harn_wrote_before_it_was_stopped_is_not_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path,json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
    let run = |prompt: &str| {
        let mut a = agent(dir.path(), |_| Ok(done()));
        a.resume(Session::open(&path).unwrap()).unwrap();
        a.set_freehand(true).unwrap();
        a.prompt(prompt, &mut |_| {}).unwrap();
        a.messages
    };
    run("first goal");
    // Stopped after writing the context file, before recording it.
    let transcript = fs::read_to_string(&path).unwrap();
    let (kept, last) = transcript.trim_end().rsplit_once('\n').unwrap();
    assert!(last.contains(r#""saved""#), "{last}");
    fs::write(&path, format!("{kept}\n")).unwrap();
    let text = serde_json::to_string(&run("second goal")).unwrap();
    assert!(!text.contains("loaded your edited context"), "{text}");
    assert_eq!(text.matches("first goal").count(), 1);
}

#[test]
fn edited_arguments_of_a_call_reach_the_server() {
    let call = |id: &str, args: &str| {
        vec![
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"bash","arguments":args}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            json!("[DONE]"),
        ]
    };
    let end = vec![
        json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}),
        json!("[DONE]"),
    ];
    let edit = json!({"description":"Shorten","command":"f=$(ls sessions/*/*.context.json); sed 's/\"true long text\"/\"true short\"/' $f > new && cat new > $f"});
    let (url, server) = mock::server(vec![
        call("a", r#"{ "command": "true long text" }"#),
        call("b", r#"{ "command": "true untouched" }"#),
        call("c", &edit.to_string()),
        end,
    ]);
    let home = tempfile::tempdir().unwrap();
    let config = json!({"default_model":"mock/test","providers":{"mock":{"api":"openai-chat","base_url":url}}});
    fs::write(home.path().join("config.json"), config.to_string()).unwrap();
    let out = cli(home.path())
        .arg("go")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let last = server.join().unwrap().pop().unwrap();
    assert!(last.to_string().contains("loaded your edited context"));
    let sent = |id: &str| {
        let messages = last["messages"].as_array().unwrap();
        let mut calls = messages.iter().filter_map(|m| m["tool_calls"].as_array());
        let call = calls.find(|c| c[0]["id"] == id).unwrap();
        call[0]["function"]["arguments"].clone()
    };
    assert_eq!(sent("a"), r#"{"command":"true short"}"#);
    assert_eq!(sent("b"), r#"{ "command": "true untouched" }"#);
}

#[test]
fn the_cost_of_a_prompt_starts_anew_with_another_session() {
    let dir = tempfile::tempdir().unwrap();
    let open = |id: &str| {
        let path = dir.path().join(format!("{id}.jsonl"));
        fs::write(&path,json!({"type":"session","version":1,"id":id,"cwd":dir.path(),"created":"20261210T100000","model":"test/model"}).to_string()+"\n").unwrap();
        Session::open(&path).unwrap()
    };
    let mut a = agent(dir.path(), |_| Ok(done()));
    a.resume(open("first")).unwrap();
    a.prompt("one", &mut |_| {}).unwrap();
    a.prompt("two", &mut |_| {}).unwrap();
    a.resume(open("second")).unwrap();
    assert_eq!(a.meter.prompt_cost(), (None, None));
}

#[test]
fn an_image_nobody_has_seen_survives_an_automatic_compaction() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("old.png"), b"old").unwrap();
    fs::write(dir.path().join("shot.png"), b"png").unwrap();
    let images = |req: &Request| {
        let blocks = req.messages.iter().flat_map(|m| &m.content);
        blocks
            .filter_map(|b| match b {
                Block::Image { data, .. } => Some(data.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let full = Rc::new(RefCell::new(0));
    let refusals = full.clone();
    let seen = Rc::new(RefCell::new(vec![]));
    let sent = seen.clone();
    let mut a = agent(dir.path(), move |req| {
        if !req.tools.is_empty() {
            if *refusals.borrow() > 0 {
                *refusals.borrow_mut() -= 1;
                return Err(error("context_length_exceeded"));
            }
            sent.borrow_mut().push(images(req));
        }
        Ok(done())
    });
    a.set_freehand(true).unwrap();
    a.prompt("look at @old.png", &mut |_| {}).unwrap();
    *full.borrow_mut() = 1;
    a.prompt("look at @shot.png", &mut |_| {}).unwrap();
    assert_eq!(*seen.borrow(), [vec!["b2xk"], vec!["cG5n"]]);
    // Images that do not fit even then are not carried over for ever.
    *full.borrow_mut() = 3;
    assert!(a.prompt("look at @shot.png", &mut |_| {}).is_err());
    a.prompt("go on", &mut |_| {}).unwrap();
    assert!(seen.borrow()[2].is_empty());
}

/// Prices of one dollar per million tokens.
fn priced(a: &mut Agent, dir: &Path, max: Option<f64>) {
    let mut config = Config::default();
    config.pricing.fetch = Some(false);
    config.pricing.models.insert(
        "test/model".into(),
        serde_json::from_value(json!({"input":1,"output":1})).unwrap(),
    );
    a.meter.prices = Prices::new(&config, dir.into());
    a.meter.max_cost_usd = max;
}

fn saved(dir: &Path) -> PathBuf {
    let path = dir.join("session.jsonl");
    let header = json!({"type":"session","version":1,"id":"abcd","cwd":dir,"created":"20261210T100000","model":"test/model"});
    fs::write(&path, format!("{header}\n")).unwrap();
    path
}

#[test]
fn a_prompt_cancelled_before_it_is_sent_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = saved(dir.path());
    let mut a = agent(dir.path(), |_| panic!("nothing is sent"));
    a.resume(Session::open(&path).unwrap()).unwrap();
    a.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    a.prompt("delete everything", &mut |_| {}).unwrap();
    assert!(a.messages.is_empty());
    assert!(!fs::read_to_string(&path).unwrap().contains("delete"));
}

#[test]
fn calls_of_one_answer_share_the_budget_as_it_shrinks() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("helpers.cost");
    let first = format!("echo 'one 0.4' > '{}'", file.display());
    let mut turn = 0;
    let mut a = agent(dir.path(), move |req| {
        turn += 1;
        if turn > 1 {
            let text = history(req);
            assert!(text.contains("left=0.5998"), "{text}");
            return Ok(done());
        }
        let mut both = bash("a", &first);
        both.content
            .extend(bash("b", "echo left=$HARN_MAX_COST").content);
        Ok(both)
    });
    priced(&mut a, dir.path(), Some(1.0));
    a.meter.helpers_file = Some(file);
    a.tool_ctx.extra_env = vec![("HARN_MAX_COST".into(), "1".into())];
    a.set_freehand(true).unwrap();
    a.prompt("go", &mut |_| {}).unwrap();
}

#[test]
fn an_interrupted_answer_counts_the_text_it_had() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = agent(dir.path(), |_| {
        // Anthropic reports the input first, with one token of output.
        let mut message = reply(Block::Text {
            text: "word ".repeat(400),
        });
        message.stop_reason = Some(StopReason::Aborted);
        message.usage = Some(Usage {
            input: 1000,
            output: 1,
            ..Default::default()
        });
        Ok(message)
    });
    a.prompt("go", &mut |_| {}).unwrap();
    let usage = a.meter.prompt_usage();
    assert_eq!(usage.input, 1000);
    assert!(usage.output >= 400, "{usage:?}");
}

#[test]
fn an_unpriced_helper_only_hides_the_cost_of_its_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("helpers.cost");
    let mut a = agent(dir.path(), |_| Ok(done()));
    priced(&mut a, dir.path(), None);
    a.meter.helpers_file = Some(file.clone());
    a.prompt("one", &mut |_| {}).unwrap();
    fs::write(&file, "x unknown\n").unwrap();
    a.collect_helpers().unwrap();
    assert_eq!(a.meter.prompt_cost().0, None);
    // A helper that ends between two prompts belongs to the one that started it.
    fs::write(&file, "y 0.5\n").unwrap();
    a.prompt("two", &mut |_| {}).unwrap();
    assert!(a.meter.prompt_cost().0.unwrap() < 0.01);
    assert_eq!(a.meter.session_cost(), None);
}

#[test]
fn a_compaction_takes_one_of_the_turns() {
    for (turns, ends) in [(1, false), (2, true)] {
        let dir = tempfile::tempdir().unwrap();
        let sent = Rc::new(RefCell::new(0));
        let count = sent.clone();
        let mut a = agent(dir.path(), move |req| {
            *count.borrow_mut() += 1;
            match req.tools.is_empty() || *count.borrow() > 2 {
                true => Ok(done()),
                false => Err(error("context_length_exceeded")),
            }
        });
        a.set_freehand(true).unwrap();
        a.max_turns = turns;
        let result = a.prompt("go", &mut |_| {});
        assert_eq!(result.is_ok(), ends, "{result:?}");
        assert_eq!(*sent.borrow(), if ends { 3 } else { 2 });
        // The request waits for the next prompt.
        assert!(
            serde_json::to_string(&a.messages)
                .unwrap()
                .contains("word for word:\\ngo")
        );
    }
}

#[test]
fn a_session_finds_the_cost_of_a_helper_that_outlived_the_run() {
    let home = tempfile::tempdir().unwrap();
    let probe = "printf 'file=%s account=%s' \"$HARN_COST_FILE\" \"$HARN_ACCOUNT\"";
    let (url, server) = mock::server(vec![
        chat_bash(probe),
        chat_reply("one"),
        chat_reply("two"),
        chat_reply("three"),
    ]);
    mock_config(home.path(), &url);
    let run = |args: &[&str]| {
        let out = cli(home.path()).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["-q", "--account", "work", "go"]);
    let sessions = home.path().join("sessions");
    let folder = fs::read_dir(&sessions).unwrap().next().unwrap().unwrap();
    let find = |end: &str| {
        let files = fs::read_dir(folder.path()).unwrap();
        let mut paths = files.map(|f| f.unwrap().path());
        paths.find(|p| p.to_string_lossy().ends_with(end))
    };
    let transcript = find(".jsonl").unwrap();
    let session = Session::open(&transcript).unwrap();
    let file = session.helpers_file();
    let text = fs::read_to_string(&transcript).unwrap();
    let place = format!("file={} account=work", file.display());
    assert!(text.contains(&place), "{text}");
    // It goes on in the background and reports twice, before and after a resume.
    for (total, prompt) in [("0.5", "again"), ("0.75", "and again")] {
        fs::write(&file, format!("late {total}\n")).unwrap();
        run(&["-q", "-c", prompt]);
        assert!(!file.exists());
    }
    server.join().unwrap();
    let report: Value = serde_json::from_str(&run(&["usage", "model", "--json"])).unwrap();
    let rows = report.as_array().unwrap();
    let helper = rows.iter().find(|r| r["group"] == "harn/helper").unwrap();
    assert_eq!(helper["cost_usd"], 0.75);
    assert_eq!(helper["turns"], 0);
    assert_eq!(helper["cost_sources"], json!(["helper"]));
    let id = session.header.id.clone();
    fs::write(&file, "late 0.8\n").unwrap();
    run(&["sessions", "rm", &id]);
    assert!(!file.exists() && !transcript.exists());
}

fn repl(home: &Path, args: &[&str], env: &[(&str, &str)], input: &str) -> std::process::Output {
    use std::{io::Write, process::Stdio};
    let mut child = cli(home)
        .args(args)
        .arg("--repl")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

#[test]
fn an_explicit_mode_wins_over_the_one_of_a_resumed_session() {
    let home = tempfile::tempdir().unwrap();
    let (url, server) = mock::server(vec![chat_reply("one"), chat_reply("two")]);
    mock_config(home.path(), &url);
    let out = cli(home.path()).args(["-q", "one"]).output().unwrap();
    assert!(out.status.success());
    let folder = fs::read_dir(home.path().join("sessions")).unwrap().next();
    let mut files = fs::read_dir(folder.unwrap().unwrap().path()).unwrap();
    let path = files
        .find_map(|f| {
            Some(f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        })
        .unwrap();
    let input = format!("/resume {}\ntwo\n/quit\n", path.display());
    let out = repl(home.path(), &["--mode", "tools"], &[], &input);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("Resumed") && err.contains("tools mode"),
        "{err}"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests[1]["tools"].as_array().unwrap().len(), 4);
}

#[test]
fn a_model_after_claude_can_start_helpers_and_the_mode_is_not_a_choice() {
    let home = tempfile::tempdir().unwrap();
    let (url, server) = mock::server(vec![
        chat_reply("one"),
        chat_bash("printf 'model=%s' \"$HARN_MODEL\""),
        chat_reply("three"),
    ]);
    mock_config(home.path(), &url);
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let input = "one\n/model claude-code/sonnet\ntwo\n/model mock/other\nthree\n/quit\n";
    let out = repl(
        home.path(),
        &[],
        &[("HARN_CLAUDE_BIN", bin.to_str().unwrap())],
        input,
    );
    assert!(out.status.success(), "{out:?}");
    let requests = server.join().unwrap();
    assert!(requests[2].to_string().contains("model=mock/other"));
    assert!(system(&requests[1]).contains("\"$HARN\" -q --no-session"));
    // Freehand from start to end: Claude Code has its own tools, not another mode.
    assert_eq!(requests[1]["tools"].as_array().unwrap().len(), 1);
    let folder = fs::read_dir(home.path().join("sessions")).unwrap().next();
    for file in fs::read_dir(folder.unwrap().unwrap().path()).unwrap() {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        let later = text
            .split_once("model_change")
            .map_or("", |(_, later)| later);
        assert!(!later.contains(r#""mode":"tools""#), "{text}");
    }
}

#[test]
fn json_output_holds_only_events_and_counts_a_refused_answer() {
    let home = tempfile::tempdir().unwrap();
    let (url, server) = mock::server(vec![vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":1000,"output_tokens":1}}}),
        json!({"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{"output_tokens":100}}),
    ]]);
    let env = [
        ("ANTHROPIC_BASE_URL", url.as_str()),
        ("ANTHROPIC_API_KEY", "fixture-key"),
        ("HARN_MODEL", "anthropic/test"),
    ];
    let out = cli(home.path()).arg("notes").output().unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    let notes = PathBuf::from(stderr.trim().rsplit_once(" at ").unwrap().1);
    fs::create_dir_all(notes.parent().unwrap()).unwrap();
    fs::write(&notes, "build with make").unwrap();
    let out = repl(home.path(), &["--json"], &env, "/notes\ngo\n/quit\n");
    server.join().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("build with make"));
    let events: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let result = events.iter().find(|e| e["type"] == "result").unwrap();
    assert_eq!(result["data"]["is_error"], true);
    assert_eq!(result["data"]["usage"]["input"], 1000);
    assert_eq!(result["data"]["usage"]["output"], 100);
    let out = cli(home.path())
        .args(["--json", "skills"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn every_route_collects_the_helpers_of_a_session() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let probe = "printf 'file=%s' \"$HARN_COST_FILE\"";
    let (url, server) = mock::server(vec![chat_reply("one"), chat_bash(probe), chat_reply("two")]);
    mock_config(home.path(), &url);
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    let run = |cwd: &Path, args: &[&str]| {
        let out = cli(home.path())
            .current_dir(cwd)
            .env("HARN_CLAUDE_BIN", &bin)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    run(home.path(), &["-q", "one"]);
    let folder = fs::read_dir(home.path().join("sessions")).unwrap().next();
    let mut files = fs::read_dir(folder.unwrap().unwrap().path()).unwrap();
    let path = files
        .find_map(|f| {
            Some(f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        })
        .unwrap();
    // A relative path from another directory still means one file for everyone.
    let copy = other.path().join("saved.jsonl");
    fs::copy(&path, &copy).unwrap();
    run(other.path(), &["-q", "-r", "saved.jsonl", "two"]);
    let requests = server.join().unwrap();
    let file = Session::open(&copy).unwrap().helpers_file();
    let shown = other
        .path()
        .canonicalize()
        .unwrap()
        .join(file.file_name().unwrap());
    assert!(
        requests[2]
            .to_string()
            .contains(&format!("file={}", shown.display()))
    );
    // Claude Code starts no helpers, but one of an earlier turn may still report.
    fs::write(&file, "late 0.5\n").unwrap();
    run(
        other.path(),
        &[
            "-q",
            "-r",
            "saved.jsonl",
            "-m",
            "claude-code/sonnet",
            "three",
        ],
    );
    assert!(!file.exists());
    assert!(
        fs::read_to_string(&copy)
            .unwrap()
            .contains(r#""helper":"late""#)
    );
}

#[test]
fn a_stream_that_fails_after_it_began_is_charged_before_a_retry() {
    let home = tempfile::tempdir().unwrap();
    let start = json!({"type":"message_start","message":{"usage":{"input_tokens":1_000_000,"output_tokens":1}}});
    let overloaded = json!({"type":"error","error":{"type":"overloaded_error","message":"busy"}});
    for events in [vec![start.clone(), overloaded], vec![start]] {
        let (url, server) = mock::server(vec![events]);
        let config = json!({"pricing":{"models":{"anthropic/test":{"input":1,"output":1}}}});
        fs::write(home.path().join("config.json"), config.to_string()).unwrap();
        let out = cli(home.path())
            .env("ANTHROPIC_BASE_URL", &url)
            .env("ANTHROPIC_API_KEY", "fixture-key")
            .args([
                "-m",
                "anthropic/test",
                "--no-session",
                "--max-cost",
                "0.5",
                "-q",
                "go",
            ])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("reached --max-cost"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);
    }
}
