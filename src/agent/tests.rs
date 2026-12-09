use super::*;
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
    agent.prompt("test", &mut |_| {}).unwrap();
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
fn errors_and_truncated_calls_are_answered_without_running_tools() {
    for stop in [StopReason::Error, StopReason::Length] {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = agent(
            &dir,
            vec![
                assistant(stop, write_calls()),
                assistant(StopReason::Stop, vec![]),
            ],
        );
        assert!(agent.prompt("test", &mut |_| {}).is_err());
        assert_eq!(
            agent.messages.last().unwrap().content,
            vec![
                cancelled_tool_result("first".into()),
                cancelled_tool_result("second".into()),
            ]
        );
        assert!(!dir.path().join("first").exists());
        agent.prompt("resume", &mut |_| {}).unwrap();
    }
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
                assert_eq!(context_tokens, u64::MAX);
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
    let mut agent = agent(
        &dir,
        vec![
            assistant(StopReason::ToolUse, write_calls()),
            assistant(StopReason::Stop, vec![]),
        ],
    );
    let session = Session {
        path: path.clone(),
        header,
    };
    agent.attach_session(session.clone()).unwrap();
    let mut moved = false;
    assert!(
        agent
            .prompt("test", &mut |event| {
                if !moved && matches!(event, AgentEvent::ToolEnd { .. }) {
                    fs::rename(&path, &backup).unwrap();
                    moved = true;
                }
            })
            .is_err()
    );
    assert_eq!(agent.messages.last().unwrap().content.len(), 2);
    fs::rename(&backup, &path).unwrap();
    agent.prompt("resume", &mut |_| {}).unwrap();
    assert_eq!(session.load().unwrap().1, agent.messages);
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
