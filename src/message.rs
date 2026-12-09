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
}

impl Message {
    pub fn new(role: Role, content: Vec<Block>) -> Self {
        Self {
            role,
            content,
            model: None,
            usage: None,
            stop_reason: None,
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
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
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

pub fn for_model(messages: &[Message], model: &ModelRef) -> Vec<Message> {
    messages
        .iter()
        .cloned()
        .filter_map(|mut message| {
            if message.model.as_ref() != Some(model) {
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
        for other in ["anthropic/b", "openrouter/a"] {
            assert_eq!(
                for_model(&[message.clone()], &other.parse().unwrap())[0].content,
                vec![Block::Text { text: "hi".into() }]
            );
        }
    }
}
