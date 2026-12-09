use crate::{
    context,
    message::{Block, Message, Role, StopReason, Usage, for_model},
    provider::{Event, ModelRef, Provider, ProviderError, Request, with_retry},
    tools::{Tool, ToolCtx, ToolOutput},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum AgentEvent {
    Provider(Event),
    ToolStart {
        id: String,
        name: String,
        args: Value,
    },
    ToolEnd {
        id: String,
        output: String,
        is_error: bool,
    },
    TurnEnd {
        turn: usize,
        usage: Usage,
        cumulative: Usage,
        context_tokens: u64,
        status: String,
    },
    Error(String),
}

pub struct Agent {
    pub provider: Box<dyn Provider>,
    pub model: ModelRef,
    pub tools: Vec<Box<dyn Tool>>,
    pub system: String,
    pub messages: Vec<Message>,
    pub cwd: PathBuf,
    pub max_turns: usize,
    pub cancel: Arc<AtomicBool>,
    pub max_tokens: u32,
    pub reasoning: Option<String>,
    pub tool_ctx: ToolCtx,
}

fn compact(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

fn cancelled_tool_result(call_id: String) -> Block {
    Block::ToolResult {
        call_id,
        content: "[harn] cancelled".into(),
        is_error: true,
    }
}

impl Agent {
    pub fn new(
        provider: Box<dyn Provider>,
        model: ModelRef,
        tools: Vec<Box<dyn Tool>>,
        cwd: PathBuf,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        Self {
            provider,
            model,
            tools,
            system: context::system_prompt(&cwd),
            messages: vec![],
            tool_ctx: ToolCtx::new(cwd.clone(), cancel.clone()),
            cwd,
            max_turns: 100,
            cancel,
            max_tokens: 8192,
            reasoning: None,
        }
    }

    pub fn prompt(
        &mut self,
        text: impl Into<String>,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<(), ProviderError> {
        self.messages.push(Message::text(Role::User, text));
        self.tool_ctx.cwd = self.cwd.clone();
        self.tool_ctx.cancel = self.cancel.clone();
        let mut cumulative = Usage::default();
        let mut continuations = 0;
        for turn in 1..=self.max_turns {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let req = Request {
                system: self.system.clone(),
                messages: for_model(&self.messages, &self.model),
                tools: self.tools.iter().map(|t| t.spec()).collect(),
                max_tokens: self.max_tokens,
                reasoning: self.reasoning.clone(),
            };
            let result = with_retry(&self.cancel, || {
                self.provider.stream(
                    &req,
                    &mut |event| on(AgentEvent::Provider(event.clone())),
                    &self.cancel,
                )
            });
            let assistant = match result {
                Ok(m) => m,
                Err(_) if self.cancel.load(Ordering::Relaxed) => return Ok(()),
                Err(e) => {
                    on(AgentEvent::Error(e.to_string()));
                    return Err(e);
                }
            };
            let usage = assistant.usage.unwrap_or_default();
            cumulative += usage;
            let input = usage.input + usage.cache_read + usage.cache_write;
            let context_tokens = input + usage.output;
            let status = format!(
                "turn {turn} · ctx {} · in {} (cache {}) · out {}",
                compact(context_tokens),
                compact(input),
                compact(usage.cache_read),
                compact(usage.output)
            );
            let stop = assistant.stop_reason;
            let calls: Vec<_> = assistant
                .content
                .iter()
                .filter_map(|b| match b {
                    Block::ToolCall {
                        id,
                        name,
                        arguments,
                    } => Some((id.clone(), name.clone(), arguments.clone())),
                    _ => None,
                })
                .collect();
            self.messages.push(assistant);
            on(AgentEvent::TurnEnd {
                turn,
                usage,
                cumulative,
                context_tokens,
                status,
            });
            if self.cancel.load(Ordering::Relaxed) || stop == Some(StopReason::Aborted) {
                if !calls.is_empty() {
                    self.messages.push(Message::new(
                        Role::User,
                        calls
                            .into_iter()
                            .map(|(id, _, _)| cancelled_tool_result(id))
                            .collect(),
                    ));
                }
                return Ok(());
            }
            if stop == Some(StopReason::Error) {
                let e = ProviderError::new("provider stopped with an error");
                on(AgentEvent::Error(e.to_string()));
                return Err(e);
            }
            if calls.is_empty() {
                if stop == Some(StopReason::Length) && continuations < 2 {
                    continuations += 1;
                    self.messages.push(Message::text(
                        Role::User,
                        "[harn] Your response was cut off by the output limit; continue.",
                    ));
                    continue;
                }
                return Ok(());
            }
            let mut results = Vec::new();
            for (id, name, args) in calls {
                if self.cancel.load(Ordering::Relaxed) {
                    results.push(cancelled_tool_result(id));
                    continue;
                }
                on(AgentEvent::ToolStart {
                    id: id.clone(),
                    name: name.clone(),
                    args: args.clone(),
                });
                let output = if !args.is_object() {
                    ToolOutput::error("invalid JSON tool arguments (expected an object)")
                } else if let Some(tool) = self.tools.iter().find(|t| t.spec().name == name) {
                    tool.run(&args, &self.tool_ctx)
                } else {
                    ToolOutput::error(format!("unknown tool: {name}"))
                };
                on(AgentEvent::ToolEnd {
                    id: id.clone(),
                    output: output.content.clone(),
                    is_error: output.is_error,
                });
                results.push(Block::ToolResult {
                    call_id: id,
                    content: output.content,
                    is_error: output.is_error,
                });
            }
            self.messages.push(Message::new(Role::User, results));
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
        }
        let e = ProviderError::new(format!("maximum turns ({}) reached", self.max_turns));
        on(AgentEvent::Error(e.to_string()));
        Err(e)
    }
}

#[cfg(test)]
mod tests {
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
}
