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
