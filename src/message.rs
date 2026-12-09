use crate::provider::ModelRef;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Block>,
    pub model: Option<ModelRef>,
    pub usage: Option<Usage>,
    pub stop_reason: Option<StopReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<Replay>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    pub api: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub phases: std::collections::BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub namespaces: std::collections::BTreeMap<String, String>,
}

impl Message {
    pub fn new(role: Role, content: Vec<Block>) -> Self {
        Self {
            role,
            content,
            model: None,
            usage: None,
            stop_reason: None,
            replay: None,
        }
    }

    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self::new(role, vec![Block::Text { text: text.into() }])
    }

    pub fn assistant(model: &ModelRef) -> Self {
        Self {
            model: Some(model.clone()),
            ..Self::new(Role::Assistant, vec![])
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Thinking {
        text: String,
        signature: Option<String>,
        opaque: Option<Value>,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
    },
    ToolResult {
        call_id: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    Stop,
    ToolUse,
    Length,
    Error,
    Aborted,
}

/// Results for calls in the trailing assistant turn that have not been answered.
pub(crate) fn pending_tool_results(messages: &[Message]) -> Vec<Block> {
    let mut calls = Vec::new();
    for message in messages {
        if message.role == Role::Assistant {
            calls.clear();
            for block in &message.content {
                if let Block::ToolCall { id, .. } = block {
                    calls.push(id);
                }
            }
        } else {
            for block in &message.content {
                if let Block::ToolResult { call_id, .. } = block {
                    calls.retain(|id| *id != call_id);
                }
            }
        }
    }
    calls
        .into_iter()
        .map(|id| Block::ToolResult {
            call_id: id.clone(),
            content: "[harn] cancelled".into(),
            is_error: true,
        })
        .collect()
}

pub(crate) fn keep_thinking(m: &Message, model: &ModelRef, api: &str) -> bool {
    if let Some(replay) = &m.replay {
        return replay.api == api && (api == "anthropic" || m.model.as_ref() == Some(model));
    }
    m.model.as_ref() == Some(model)
        || (api == "anthropic" && m.model.as_ref().is_some_and(|m| m.provider == "anthropic"))
}

/// Some chat servers parse historical arguments as JSON on every request.
pub(crate) fn wire_arguments(message: &Message, args: &Value) -> String {
    match args {
        Value::String(_) if message.stop_reason == Some(StopReason::Length) => "{}".into(),
        Value::String(raw) => raw.clone(),
        other => other.to_string(),
    }
}

pub fn for_model(messages: &[Message], model: &ModelRef) -> Vec<Message> {
    messages
        .iter()
        .cloned()
        .filter_map(|mut message| {
            if message.model.as_ref() != Some(model)
                && !(model.provider == "anthropic" && keep_thinking(&message, model, "anthropic"))
            {
                message
                    .content
                    .retain(|b| !matches!(b, Block::Thinking { .. }));
            }
            (!message.content.is_empty()).then_some(message)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_is_model_specific() {
        let model: ModelRef = "anthropic/a".parse().unwrap();
        let mut message = Message::assistant(&model);
        message.content = vec![
            Block::Thinking {
                text: "private".into(),
                signature: Some("sig".into()),
                opaque: None,
            },
            Block::Text { text: "hi".into() },
        ];
        assert_eq!(for_model(&[message.clone()], &model), vec![message.clone()]);
        assert_eq!(
            for_model(&[message.clone()], &"anthropic/b".parse().unwrap()),
            vec![message.clone()]
        );
        for other in ["openrouter/a", "openai/a"] {
            assert_eq!(
                for_model(&[message.clone()], &other.parse().unwrap())[0].content,
                vec![Block::Text { text: "hi".into() }]
            );
        }
    }
    #[test]
    fn signed_empty_thinking_survives_anthropic_handoff_only() {
        let mut m = Message::assistant(&"private/old".parse().unwrap());
        m.content.push(Block::Thinking {
            text: "".into(),
            signature: Some("signed".into()),
            opaque: None,
        });
        m.replay = Some(Replay {
            api: "anthropic".into(),
            ..Default::default()
        });
        assert!(keep_thinking(
            &m,
            &"other/new".parse().unwrap(),
            "anthropic"
        ));
        assert!(!keep_thinking(&m, m.model.as_ref().unwrap(), "openai-chat"));
    }
}
