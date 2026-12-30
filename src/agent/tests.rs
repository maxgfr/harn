use super::*;
use serde_json::Value;
use serde_json::json;
use std::cell::RefCell;
use std::collections::VecDeque;

struct Scripted(RefCell<VecDeque<Message>>);

impl Provider for Scripted {
    fn stream(
        &self,
        req: &Request,
        on: &mut dyn FnMut(&Event),
        _: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        // Like real providers, reject a transcript with unanswered tool calls.
        for (index, message) in req.messages.iter().enumerate() {
            for block in &message.content {
                if let Block::ToolCall { id, .. } = block {
                    let answered = req.messages.get(index + 1).is_some_and(|next| {
                        next.role == Role::User && next.content.iter().any(|block| {
                            matches!(block, Block::ToolResult { call_id, .. } if call_id == id)
                        })
                    });
                    if !answered {
                        return Err(ProviderError::new("unanswered tool call"));
                    }
                }
            }
        }
        let message = self.0.borrow_mut().pop_front().expect("unexpected turn");
        on(&Event::Done(message.clone()));
        Ok(message)
    }
}

fn assistant(stop_reason: StopReason, content: Vec<Block>) -> Message {
    Message {
        stop_reason: Some(stop_reason),
        usage: Some(Usage {
            input: 100,
            output: 10,
            cache_read: 0,
            cache_write: 0,
        }),
        ..Message::new(Role::Assistant, content)
    }
}

fn agent(dir: &tempfile::TempDir, messages: Vec<Message>) -> Agent {
    Agent::new(
        Box::new(Scripted(RefCell::new(messages.into()))),
        "test/model".parse().unwrap(),
        crate::tools::default_tools(),
        dir.path().into(),
    )
}

#[test]
fn replay_phases_in_buffered_provider_event() {
    // Both event payloads precede their tags, so Serde must buffer them.
    let json = r#"{"data":{"data":{
        "role":"assistant","content":[{"type":"text","text":"done"}],
        "replay":{"api":"openai-responses","phases":{"0":"final_answer"}}
    },"type":"done"},"type":"provider"}"#;
    let AgentEvent::Provider(Event::Done(message)) = serde_json::from_str(json).unwrap() else {
        panic!("expected a completed provider message");
    };
    assert_eq!(
        message.replay.unwrap().phases,
        [(0, "final_answer".into())].into()
    );
}

#[test]
fn invalid_arguments_and_unknown_tools() {
    let dir = tempfile::tempdir().unwrap();
    let calls = vec![
        Block::ToolCall {
            id: "a".into(),
            name: "write".into(),
            arguments: json!("invalid json"),
        },
        Block::ToolCall {
            id: "b".into(),
            name: "unknown".into(),
            arguments: json!({}),
        },
    ];
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, calls),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    let mut errors = 0;
    let mut cumulative = Usage::default();
    agent
        .prompt("test", &mut |event| match event {
            AgentEvent::ToolEnd { is_error: true, .. } => errors += 1,
            AgentEvent::TurnEnd { cumulative: u, .. } => cumulative = u,
            _ => {}
        })
        .unwrap();
    assert_eq!(errors, 2);
    assert_eq!(cumulative.input, 200);
    assert!(matches!(&agent.messages[2].content[..], [
        Block::ToolResult { call_id: a, is_error: true, .. },
        Block::ToolResult { call_id: b, is_error: true, .. },
    ] if a == "a" && b == "b"));
}

#[test]
fn length_continuations_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let responses = vec![
        assistant(
            StopReason::Length,
            vec![Block::Text {
                text: "partial".into()
            }]
        );
        3
    ];
    let mut agent = agent(&dir, responses);
    assert!(
        agent
            .prompt("test", &mut |_| {})
            .unwrap_err()
            .to_string()
            .contains("incomplete")
    );
    assert_eq!(agent.messages.len(), 6);
    for i in [2, 4] {
        assert!(
            matches!(&agent.messages[i].content[0], Block::Text { text } if text.contains("cut off"))
        );
    }
}

#[test]
fn max_turns_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::Length, vec![])]);
    agent.max_turns = 1;
    assert!(
        agent
            .prompt("test", &mut |_| {})
            .unwrap_err()
            .to_string()
            .contains("maximum turns")
    );
    agent.cancel.store(true, Ordering::Relaxed);
    assert!(agent.prompt("test", &mut |_| {}).is_ok());
}

fn write_calls() -> Vec<Block> {
    ["first", "second"]
        .into_iter()
        .map(|id| Block::ToolCall {
            id: id.into(),
            name: "write".into(),
            arguments: json!({"path": id, "content": "hello"}),
        })
        .collect()
}

#[test]
fn cancel_at_turn_end_closes_every_call_and_can_resume() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, write_calls()),
            assistant(
                StopReason::Stop,
                vec![Block::Text {
                    text: "resumed".into(),
                }],
            ),
        ],
    );
    let cancel = agent.cancel.clone();
    agent
        .prompt("write files", &mut |event| {
            if matches!(event, AgentEvent::TurnEnd { .. }) {
                cancel.store(true, Ordering::Relaxed);
            }
            assert!(!matches!(event, AgentEvent::ToolStart { .. }));
        })
        .unwrap();
    assert_eq!(agent.messages.len(), 3);
    let results = agent.messages.last().unwrap();
    assert_eq!(results.role, Role::User);
    assert_eq!(
        results.content,
        vec![
            Block::ToolResult {
                call_id: "first".into(),
                content: "[harn] cancelled".into(),
                is_error: true,
            },
            Block::ToolResult {
                call_id: "second".into(),
                content: "[harn] cancelled".into(),
                is_error: true,
            },
        ]
    );
    assert!(!dir.path().join("first").exists());
    assert!(!dir.path().join("second").exists());

    cancel.store(false, Ordering::Relaxed);
    agent.prompt("resume", &mut |_| {}).unwrap();
    assert_eq!(
        agent.messages.last().unwrap().content,
        vec![Block::Text {
            text: "resumed".into()
        }]
    );
}

#[test]
fn aborted_response_closes_pending_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::Aborted, write_calls())]);
    agent.prompt("write files", &mut |_| {}).unwrap();
    let results = agent.messages.last().unwrap();
    assert_eq!(results.role, Role::User);
    assert_eq!(
        results.content,
        vec![
            cancelled_tool_result("first".into()),
            cancelled_tool_result("second".into()),
        ]
    );
}

#[test]
fn cancel_between_tools_preserves_completed_results() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::ToolUse, write_calls())]);
    let cancel = agent.cancel.clone();
    agent
        .prompt("write files", &mut |event| {
            if matches!(event, AgentEvent::ToolEnd { .. }) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    let results = agent.messages.last().unwrap();
    assert_eq!(results.role, Role::User);
    assert_eq!(results.content.len(), 2);
    assert!(
        matches!(&results.content[0], Block::ToolResult { call_id, is_error: false, .. } if call_id == "first")
    );
    assert_eq!(results.content[1], cancelled_tool_result("second".into()));
    assert!(dir.path().join("first").exists());
    assert!(!dir.path().join("second").exists());
}

#[test]
fn errors_are_answered_without_running_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::Error, write_calls()),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    assert!(agent.prompt("test", &mut |_| {}).is_err());
    assert_eq!(
        agent.messages.last().unwrap().content,
        vec![
            cancelled_tool_result("first".into()),
            cancelled_tool_result("second".into())
        ]
    );
    assert!(!dir.path().join("first").exists());
    agent.prompt("resume", &mut |_| {}).unwrap();
}

#[test]
fn truncated_calls_get_results_and_only_consecutive_turns_count() {
    let dir = tempfile::tempdir().unwrap();
    let truncated = assistant(StopReason::Length, write_calls());
    let mut agent = agent(
        &dir,
        vec![
            truncated.clone(),
            truncated.clone(),
            assistant(
                StopReason::ToolUse,
                vec![Block::ToolCall {
                    id: "read".into(),
                    name: "read".into(),
                    arguments: json!({"path":"missing"}),
                }],
            ),
            truncated.clone(),
            truncated.clone(),
            assistant(StopReason::Stop, vec![]),
            truncated.clone(),
            truncated.clone(),
            truncated,
        ],
    );
    agent.max_tokens = 123;
    agent.prompt("recover", &mut |_| {}).unwrap();
    let error = agent.prompt("bounded", &mut |_| {}).unwrap_err();
    assert_eq!(error.to_string(), "output limit reached during tool calls");
    let results = agent.messages.last().unwrap();
    for (block, id) in results.content.iter().zip(["first", "second"]) {
        assert!(
            matches!(block, Block::ToolResult { call_id, content, is_error: true }
            if call_id == id && content.contains("max_tokens=123") && content.contains("retry with smaller pieces"))
        );
    }
    assert_eq!(results.content.len(), 2);
    assert!(!dir.path().join("first").exists());
    assert!(!dir.path().join("second").exists());
}

#[test]
fn max_turns_keeps_tool_results() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, write_calls()),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    agent.max_turns = 1;
    assert!(agent.prompt("test", &mut |_| {}).is_err());
    assert_eq!(agent.messages.last().unwrap().content.len(), 2);
    agent.prompt("resume", &mut |_| {}).unwrap();
}

#[test]
fn cancel_at_tool_start_does_not_execute_tool() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::ToolUse, write_calls())]);
    let cancel = agent.cancel.clone();
    agent
        .prompt("test", &mut |event| {
            if matches!(event, AgentEvent::ToolStart { .. }) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert!(!dir.path().join("first").exists());
    assert!(!dir.path().join("second").exists());
    assert_eq!(
        agent.messages.last().unwrap().content,
        vec![
            cancelled_tool_result("first".into()),
            cancelled_tool_result("second".into()),
        ]
    );
}

#[test]
fn usage_overflow_is_saturated() {
    let dir = tempfile::tempdir().unwrap();
    let usage = Usage {
        input: u64::MAX,
        output: u64::MAX,
        cache_read: u64::MAX,
        cache_write: u64::MAX,
    };
    let mut message = assistant(StopReason::ToolUse, write_calls());
    message.usage = Some(usage);
    let mut final_message = assistant(StopReason::Stop, vec![]);
    final_message.usage = Some(usage);
    let mut agent = agent(&dir, vec![message, final_message]);
    agent
        .prompt("test", &mut |event| {
            if let AgentEvent::TurnEnd {
                cumulative,
                context_tokens,
                ..
            } = event
            {
                assert_eq!(cumulative, usage);
                assert_eq!(context_tokens, Some(u64::MAX));
            }
        })
        .unwrap();
}

#[test]
fn session_write_failure_preserves_results_and_retries_before_next_prompt() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let model: ModelRef = "test/model".parse().unwrap();
    let path = dir.path().join("session.jsonl");
    let backup = dir.path().join("session.backup");
    let header = crate::session::Header {
        version: 1,
        id: "01234567".into(),
        cwd: dir.path().into(),
        created: "20260101T000000".into(),
        model: model.to_string(),
    };
    let mut entry = serde_json::to_value(&header).unwrap();
    entry["type"] = json!("session");
    fs::write(&path, format!("{entry}\n")).unwrap();
    let mut calls = write_calls();
    calls[0] = Block::ToolCall {
        id: "first".into(),
        name: "bash".into(),
        arguments: json!({"description":"move the test transcript","command":"mv session.jsonl session.backup"}),
    };
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, calls),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    agent.tool_ctx.spool_dir = dir.path().join("spool");
    agent.attach_session(Session::open(&path).unwrap()).unwrap();
    assert!(agent.prompt("test", &mut |_| {}).is_err());
    assert_eq!(agent.messages.last().unwrap().content.len(), 1);
    fs::rename(&backup, &path).unwrap();
    agent.prompt("resume", &mut |_| {}).unwrap();
    assert_eq!(
        agent.session.as_ref().unwrap().load().unwrap().1,
        agent.messages
    );
}

#[test]
fn malformed_call_identifiers_are_not_persisted_or_executed() {
    let dir = tempfile::tempdir().unwrap();
    let mut calls = write_calls();
    if let Block::ToolCall { id, .. } = &mut calls[1] {
        *id = "first".into();
    }
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, calls),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    assert!(agent.prompt("test", &mut |_| {}).is_err());
    assert_eq!(agent.messages.len(), 1);
    assert!(!dir.path().join("first").exists());
    agent.prompt("resume", &mut |_| {}).unwrap();
}

#[test]
fn tool_schema_is_built_once_per_prompt() {
    struct Count(std::rc::Rc<std::cell::Cell<usize>>);
    impl Tool for Count {
        fn spec(&self) -> crate::provider::ToolSpec {
            self.0.set(self.0.get() + 1);
            crate::tools::write::Write.spec()
        }
        fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
            crate::tools::write::Write.run(args, ctx)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, write_calls()),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    agent.tools = vec![Box::new(Count(count.clone()))];
    agent.prompt("go", &mut |_| {}).unwrap();
    assert_eq!(count.get(), 1);
}

fn reads(n: usize) -> Vec<Block> {
    (0..n)
        .map(|i| Block::ToolCall {
            id: format!("r{i}"),
            name: "read".into(),
            arguments: json!({"i":i}),
        })
        .collect()
}

#[test]
fn eight_reads_overlap_and_results_follow_call_order() {
    use std::{
        sync::{Condvar, Mutex},
        time::Duration,
    };

    #[derive(Default)]
    struct Probe {
        // The first worker waits until the other seven have finished.
        counts: Mutex<(usize, usize, usize)>, // active, peak, finished
        changed: Condvar,
    }
    impl Tool for Probe {
        fn spec(&self) -> crate::provider::ToolSpec {
            crate::tools::read::Read.spec()
        }
        fn concurrent_read(&self) -> Option<&(dyn Tool + Sync)> {
            Some(self)
        }
        fn run(&self, args: &Value, _: &ToolCtx) -> ToolOutput {
            let i = args["i"].as_u64().unwrap();
            let mut counts = self.counts.lock().unwrap();
            counts.0 += 1;
            counts.1 = counts.1.max(counts.0);
            self.changed.notify_all();
            if i < 8 {
                let (guard, timed) = self
                    .changed
                    .wait_timeout_while(counts, Duration::from_secs(3), |c| {
                        c.1 < 8 || (i == 0 && c.2 < 7)
                    })
                    .unwrap();
                counts = guard;
                assert!(!timed.timed_out(), "read workers did not overlap");
            }
            counts.0 -= 1;
            counts.2 += 1;
            self.changed.notify_all();
            assert!(counts.1 <= 8);
            ToolOutput::ok(i.to_string())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, reads(19)),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    agent.tools = vec![Box::<Probe>::default()];
    let mut ends = Vec::new();
    agent
        .prompt("read", &mut |e| {
            if let AgentEvent::ToolEnd { id, .. } = e {
                ends.push(id);
            }
        })
        .unwrap();
    assert_eq!(ends, (0..19).map(|i| format!("r{i}")).collect::<Vec<_>>());
    assert_eq!(
        agent.messages[2].content,
        (0..19)
            .map(|i| Block::ToolResult {
                call_id: format!("r{i}"),
                content: i.to_string(),
                is_error: false,
            })
            .collect::<Vec<_>>()
    );
}

#[test]
fn cancel_during_read_batch_closes_all_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::ToolUse, reads(12))]);
    let cancel = agent.cancel.clone();
    let mut starts = 0;
    agent
        .prompt("read", &mut |e| {
            if let AgentEvent::ToolStart { .. } = e {
                starts += 1;
                if starts == 2 {
                    cancel.store(true, Ordering::Release);
                }
            }
        })
        .unwrap();
    assert_eq!(starts, 2);
    assert_eq!(agent.messages[2].content.len(), 12);
    for (i, result) in agent.messages[2].content.iter().enumerate().skip(1) {
        assert_eq!(result, &cancelled_tool_result(format!("r{i}")));
    }
}

#[test]
fn mixed_read_and_bash_turn_is_entirely_sequential() {
    let dir = tempfile::tempdir().unwrap();
    let mut calls = reads(2);
    calls.push(Block::ToolCall {
        id: "b".into(),
        name: "bash".into(),
        arguments: json!({"command":"true","description":"check"}),
    });
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, calls),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    let mut events = Vec::new();
    agent
        .prompt("go", &mut |e| match e {
            AgentEvent::ToolStart { id, .. } => events.push(format!("start {id}")),
            AgentEvent::ToolEnd { id, .. } => events.push(format!("end {id}")),
            _ => {}
        })
        .unwrap();
    assert_eq!(
        events,
        [
            "start r0", "end r0", "start r1", "end r1", "start b", "end b"
        ]
    );
}

#[test]
fn notification_from_library_uses_permission_payload() {
    use crate::hooks::{Event as HookEvent, HookGroup, HookHandler, Hooks};
    let dir = tempfile::tempdir().unwrap();
    let mut agent = agent(&dir, vec![assistant(StopReason::Stop, vec![])]);
    let observer = HookGroup {
        matcher: Some("permission_prompt".into()),
        hooks: vec![HookHandler::Command {
            command: "cat > notice; echo '{\"continue\":false}'".into(),
            timeout: None,
            status_message: None,
            on_failure: None,
        }],
    };
    agent.hooks = Hooks::from_groups(dir.path(), [(HookEvent::Notification, observer)]).unwrap();
    agent.hook_interactive = true;
    agent.prompt("hello", &mut |_| {}).unwrap();
    agent
        .permission_notification("Approve this call?", &mut |_| {})
        .unwrap();
    let notice: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("notice")).unwrap()).unwrap();
    assert_eq!(notice["session_id"], agent.session_id);
    assert_eq!(notice["notification_type"], "permission_prompt");
    assert_eq!(notice["permission_mode"], "default");
    assert_eq!(notice["title"], "harn");
    assert_eq!(notice["message"], "Approve this call?");
}

#[test]
fn approval_is_per_call_shows_safe_arguments_and_fires_notification() {
    let dir = tempfile::tempdir().unwrap();
    let calls = ["first", "second"].map(|id| Block::ToolCall {
        id: id.into(),
        name: "write".into(),
        arguments: json!({"path":"file","content":"original"}),
    });
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, calls.into()),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    let rewrite = json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":"review change","updatedInput":{"file_path":"file","content":"private-rewrite"}}});
    agent.hooks = Hooks::from_config(dir.path(),&serde_json::from_value(json!({
        "Notification":[{"matcher":"permission_prompt","hooks":[{"type":"command","command":"cat >> notices"}]}],
        "PreToolUse":[{"hooks":[{"type":"command","command":format!("echo '{rewrite}'")}]}]
    })).unwrap()).unwrap();
    agent.approval = Some(Box::new(|r| {
        assert_eq!(r.reason, "review change");
        assert!(!r.summary.contains("private-rewrite"));
        r.id == "first"
    }));
    let mut results = Vec::new();
    agent
        .prompt("write", &mut |event| {
            if let AgentEvent::ToolEnd { id, is_error, .. } = event {
                results.push((id, is_error));
            }
        })
        .unwrap();
    assert_eq!(results, [("first".into(), false), ("second".into(), true)]);
    let notices = std::fs::read_to_string(dir.path().join("notices")).unwrap();
    assert_eq!(notices.lines().count(), 2);
    assert!(
        notices
            .lines()
            .all(|l| serde_json::from_str::<Value>(l).unwrap()["permission_mode"] == "default")
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("file")).unwrap(),
        "private-rewrite"
    );
    assert!(
        !serde_json::to_string(&agent.messages)
            .unwrap()
            .contains("private-rewrite")
    );
}

#[test]
fn swapping_checked_parent_for_link_during_approval_cannot_redirect_a_write() {
    use std::{fs, os::unix::fs::symlink};
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    fs::create_dir(cwd.join("permitted")).unwrap();
    fs::create_dir(cwd.join("private")).unwrap();
    let call = Block::ToolCall {
        id: "w".into(),
        name: "write".into(),
        arguments: json!({"path":"permitted/new","content":"test"}),
    };
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, vec![call]),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    agent
        .hooks
        .rules
        .add(
            &serde_json::from_value(json!({"ask":["Write"],"deny":["Edit(./private/**)"]}))
                .unwrap(),
            &cwd,
            &cwd.join("config.json"),
        )
        .unwrap();
    let root = cwd.clone();
    agent.approval = Some(Box::new(move |_| {
        fs::rename(root.join("permitted"), root.join("old")).unwrap();
        symlink(root.join("private"), root.join("permitted")).unwrap();
        true
    }));
    let mut denied = false;
    agent
        .prompt("write", &mut |e| {
            if let AgentEvent::ToolEnd { is_error, .. } = e {
                denied = is_error
            }
        })
        .unwrap();
    assert!(denied);
    assert!(!cwd.join("private/new").exists());
}

#[test]
fn no_rules_or_hooks_never_request_approval() {
    let dir = tempfile::tempdir().unwrap();
    let call = Block::ToolCall {
        id: "automatic".into(),
        name: "bash".into(),
        arguments: json!({"command":"printf ok > result && cat result"}),
    };
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, vec![call]),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    agent.tool_ctx.spool_dir = dir.path().join("spool");
    agent.approval = Some(Box::new(|_| panic!("unexpected approval prompt")));
    agent
        .prompt("go", &mut |e| {
            assert!(!matches!(e, AgentEvent::PermissionRequired { .. }))
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("result")).unwrap(),
        "ok"
    );
}

/// Run `command` as the user and return the output it streamed.
fn shell(agent: &mut Agent, command: &str) -> Result<(ToolOutput, String), ProviderError> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let bytes = seen.clone();
    let echo =
        std::sync::Mutex::new(
            Box::new(move |b: &[u8]| bytes.lock().unwrap().extend_from_slice(b))
                as Box<dyn FnMut(&[u8]) + Send>,
        );
    let output = agent.shell(command, echo, &mut |_| {})?;
    let text = String::from_utf8(seen.lock().unwrap().clone()).unwrap();
    Ok((output, text))
}

fn user_agent(dir: &tempfile::TempDir) -> Agent {
    let mut agent = agent(dir, vec![assistant(StopReason::Stop, vec![])]);
    agent.tool_ctx.spool_dir = dir.path().join("spool");
    agent
}

#[test]
fn a_user_command_streams_and_leaves_a_bounded_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = user_agent(&dir);
    let (output, seen) = shell(&mut agent, "echo out; echo err >&2; exit 4").unwrap();
    assert!(output.is_error);
    assert_eq!(seen, "out\nerr\n");
    let (_, seen) = shell(
        &mut agent,
        "echo start; head -c 60000 /dev/zero | tr '\\0' x; echo end",
    )
    .unwrap();
    assert_eq!(seen.len(), 60_010);
    agent.prompt("go on", &mut |_| {}).unwrap();
    // No model turn ran for the commands; their notes come before the prompt.
    assert_eq!(agent.messages.len(), 4);
    let note = |i: usize| agent.messages[i].content[0].note().unwrap();
    let first =
        "[harn] The user ran a command at the prompt:\n!echo out; echo err >&2; exit 4\nout\nerr\n";
    assert!(note(0).starts_with(first), "{}", note(0));
    assert!(note(0).contains("\n[exit 4 · "));
    assert!(note(1).len() < 8_300 && note(1).contains("…[truncated]…\n"));
    assert!(note(1).contains("\nstart\nxxx") && note(1).contains("xxxend\n"));
}

#[test]
fn hooks_screen_user_commands_and_their_output() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = user_agent(&dir);
    let block = json!({"decision":"block","reason":"withheld"}).to_string();
    agent.hooks = Hooks::from_config(dir.path(), &serde_json::from_value(json!({
        "UserPromptSubmit":[{"hooks":[{"type":"command","command":"cat > asked; ! grep -q forbidden asked || echo '{\"decision\":\"block\",\"reason\":\"not here\"}'"}]}],
        "PostToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":format!("echo '{block}'")}]}]
    })).unwrap()).unwrap();
    assert!(shell(&mut agent, "touch forbidden").is_err());
    assert!(!dir.path().join("forbidden").exists());
    assert!(agent.messages.is_empty());
    // The user sees the output; the model gets what the hook allows and nothing is spooled.
    let (_, seen) = shell(&mut agent, "echo private_fixture").unwrap();
    assert_eq!(seen, "private_fixture\n");
    let asked: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("asked")).unwrap()).unwrap();
    assert_eq!(asked["prompt"], "!echo private_fixture");
    let note = agent.messages[0].content[0].note().unwrap();
    assert!(note.contains("withheld"), "{note}");
    assert!(!dir.path().join("spool").exists());
}

#[test]
fn the_size_of_the_history_counts_only_what_is_sent() {
    let model: ModelRef = "test/model".parse().unwrap();
    let mut answer = Message::assistant(&model);
    answer.content = vec![Block::Text {
        text: "a".repeat(400),
    }];
    let size = freehand::history_tokens(std::slice::from_ref(&answer), &model);
    assert!((100..130).contains(&size), "{size}");
    // harn's own records about the answer are not sent.
    answer.usage = Some(Usage::default());
    answer.replay = Some(crate::message::Replay {
        api: "x".repeat(4_000),
        ..Default::default()
    });
    assert_eq!(
        freehand::history_tokens(std::slice::from_ref(&answer), &model),
        size
    );
}

struct Answer<F>(RefCell<F>);
impl<F: FnMut(&Request) -> Result<Message, ProviderError>> Provider for Answer<F> {
    fn stream(
        &self,
        req: &Request,
        _: &mut dyn FnMut(&Event),
        _: &AtomicBool,
    ) -> Result<Message, ProviderError> {
        (self.0.borrow_mut())(req)
    }
}

fn answering(
    dir: &tempfile::TempDir,
    answer: impl FnMut(&Request) -> Result<Message, ProviderError> + 'static,
) -> Agent {
    let mut agent = agent(dir, vec![]);
    agent.backend = Backend::Native(Box::new(Answer(RefCell::new(answer))));
    agent
}

/// Prices of one dollar per million tokens.
fn priced(agent: &mut Agent, dir: &tempfile::TempDir, max: Option<f64>) {
    let mut config = crate::config::Config::default();
    config.pricing.fetch = Some(false);
    let rates = serde_json::from_value(json!({"input":1,"output":1})).unwrap();
    config.pricing.models.insert("test/model".into(), rates);
    agent.meter.prices = crate::pricing::Prices::new(&config, dir.path().into());
    agent.meter.max_cost_usd = max;
}

#[test]
fn refused_attempts_are_charged_and_stop_at_the_budget() {
    for (max, requests) in [(None, 3), (Some(0.0015), 2)] {
        let dir = tempfile::tempdir().unwrap();
        let sent = std::rc::Rc::new(RefCell::new(0));
        let count = sent.clone();
        let mut a = answering(&dir, move |_| {
            *count.borrow_mut() += 1;
            if *count.borrow() == 3 {
                return Ok(assistant(StopReason::Stop, vec![]));
            }
            let mut e = ProviderError::new("overloaded");
            e.status = Some(529);
            e.retry_after = Some(std::time::Duration::ZERO);
            e.usage = Some(Box::new(Usage {
                input: 1000,
                ..Default::default()
            }));
            Err(e)
        });
        priced(&mut a, &dir, max);
        let result = a.prompt("go", &mut |_| {});
        assert_eq!(*sent.borrow(), requests);
        if max.is_some() {
            let e = result.unwrap_err().to_string();
            assert!(e.contains("reached --max-cost"), "{e}");
            assert_eq!(a.meter.prompt_usage().input, 2000);
        } else {
            result.unwrap();
            assert_eq!(a.meter.prompt_usage().input, 2100);
        }
    }
}

#[test]
fn a_refused_summary_is_charged() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = answering(&dir, |req| {
        if !req.tools.is_empty() {
            return Ok(assistant(StopReason::Stop, vec![]));
        }
        let mut e = ProviderError::new("refused");
        e.usage = Some(Box::new(Usage {
            input: 1000,
            ..Default::default()
        }));
        Err(e)
    });
    priced(&mut a, &dir, None);
    a.prompt("go", &mut |_| {}).unwrap();
    let before = a.meter.session_cost().unwrap();
    a.compact("", &mut |_| {}).unwrap_err();
    assert!((a.meter.session_cost().unwrap() - before - 0.001).abs() < 1e-9);
}

#[test]
fn an_overflow_past_the_budget_is_not_compacted() {
    for compact in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let sent = std::rc::Rc::new(RefCell::new(0));
        let count = sent.clone();
        let mut a = answering(&dir, move |_| {
            *count.borrow_mut() += 1;
            let mut e = ProviderError::new("too long");
            e.body = Some("context_length_exceeded".into());
            e.usage = Some(Box::new(Usage {
                input: 1000,
                ..Default::default()
            }));
            Err(e)
        });
        a.tool_ctx.spool_dir = dir.path().join("spool");
        priced(&mut a, &dir, Some(0.0005));
        let result = if compact {
            a.messages = vec![Message::text(Role::User, "long")];
            a.compact("", &mut |_| {})
        } else {
            a.set_freehand(true).unwrap();
            a.prompt("go", &mut |_| {})
        };
        let e = result.unwrap_err().to_string();
        assert!(e.contains("reached --max-cost"), "{e}");
        assert_eq!(*sent.borrow(), 1);
    }
}

#[test]
fn costs_reported_while_they_are_read_are_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.helpers");
    let mut reader = agent(&dir, vec![]);
    reader.meter.helpers_file = Some(file.clone());
    std::thread::scope(|scope| {
        let helpers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    for _ in 0..200 {
                        let mut helper = agent(&dir, vec![]);
                        helper.meter.helpers_usd = 1.0;
                        helper.meter.report_file = Some(file.clone());
                        helper.meter.report(true);
                    }
                })
            })
            .collect();
        while !helpers.iter().all(|h| h.is_finished()) {
            reader.meter.collect_helpers();
        }
    });
    reader.meter.collect_helpers();
    assert_eq!(reader.meter.helpers_usd, 800.0);
}

#[test]
fn a_resumed_prompt_follows_the_sandbox_and_helpers_of_this_run() {
    use crate::session::Session;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let header = json!({"type":"session","version":1,"id":"abcd","cwd":dir.path(),"created":"20261210T100000","model":"test/model"});
    std::fs::write(&path, format!("{header}\n")).unwrap();
    let prompt = |sandbox: Option<bool>, helpers: bool, freehand: bool| {
        let seen = std::rc::Rc::new(RefCell::new(String::new()));
        let system = seen.clone();
        let mut a = answering(&dir, move |req| {
            *system.borrow_mut() = req.system.clone();
            Ok(assistant(StopReason::Stop, vec![]))
        });
        a.tool_ctx.spool_dir = dir.path().join("spool");
        a.resume(Session::open(&path).unwrap()).unwrap();
        a.set_freehand(freehand).unwrap();
        a.tool_ctx.sandbox = sandbox.map(crate::sandbox::Policy::fixture);
        if helpers {
            a.tool_ctx.extra_env = vec![("HARN".into(), "harn".into())];
        }
        a.prompt("go", &mut |_| {}).unwrap();
        seen.take()
    };
    let first = prompt(None, false, false);
    assert!(!first.contains("in a sandbox"));
    assert!(prompt(Some(true), false, false).contains("network is on"));
    let off = prompt(Some(false), false, false);
    assert!(off.contains("network is off") && !off.contains("network is on"));
    // Back without one, the prompt is the first again.
    assert_eq!(prompt(None, false, false), first);

    let plain = prompt(None, false, true);
    let helped = prompt(None, true, true);
    assert!(!plain.contains(HELPERS) && helped.contains(HELPERS));
    assert_eq!(helped.replacen(HELPERS, "", 1), plain);
    assert_eq!(prompt(None, true, true), helped);
    assert_eq!(prompt(None, false, true), plain);
}
