use crate::provider::ModelRef;
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};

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
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_phases"
    )]
    pub phases: BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub namespaces: BTreeMap<String, String>,
    /// Original argument spelling, when parsing would change the bytes in history.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub raw_arguments: BTreeMap<String, String>,
}

fn deserialize_phases<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<usize, String>, D::Error> {
    // Tagged enums buffer JSON object keys as strings, losing serde_json's
    // usual conversion back to integer keys.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Index {
        Text(String),
        Number(usize),
    }

    struct Phases;
    impl<'de> de::Visitor<'de> for Phases {
        type Value = BTreeMap<usize, String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of content indices to phases")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut phases = BTreeMap::new();
            while let Some((index, phase)) = map.next_entry()? {
                let index = match index {
                    Index::Text(key) => key.parse().map_err(de::Error::custom)?,
                    Index::Number(index) => index,
                };
                phases.insert(index, phase);
            }
            Ok(phases)
        }
    }

    if deserializer.is_human_readable() {
        deserializer.deserialize_map(Phases)
    } else {
        BTreeMap::deserialize(deserializer)
    }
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
    /// A base64 image attached to a user prompt.
    Image {
        media_type: String,
        data: String,
    },
}

impl Block {
    /// The text of a note harn left for the model, as opposed to a prompt.
    pub(crate) fn note(&self) -> Option<&str> {
        match self {
            Self::Text { text } if text.starts_with("[harn] ") => Some(text),
            _ => None,
        }
    }
}

/// Approximate prompt tokens for an image, independent of its encoded size.
pub(crate) const IMAGE_TOKENS: u64 = 1600;

pub(crate) fn data_url(media_type: &str, data: &str) -> String {
    format!("data:{media_type};base64,{data}")
}

/// Replace image data with a placeholder where history is rendered as text.
pub(crate) fn strip_images(messages: &mut [Message]) {
    for block in messages.iter_mut().flat_map(|m| &mut m.content) {
        if let Block::Image { media_type, .. } = block {
            *block = Block::Text {
                text: format!("[image {media_type}]"),
            };
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    pub fn total_input(self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }
    pub fn cache_percent(self) -> f64 {
        100.0 * self.cache_read as f64 / self.total_input().max(1) as f64
    }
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

impl Replay {
    pub(crate) fn parse_arguments(&mut self, id: &str, raw: String) -> Value {
        match serde_json::from_str::<Value>(&raw) {
            Ok(args) => {
                let canonical = args.to_string();
                if args.is_string() || canonical != raw {
                    self.raw_arguments.insert(id.into(), raw);
                }
                args
            }
            Err(_) => Value::String(raw),
        }
    }
}

/// Some chat servers parse historical arguments as JSON on every request.
pub(crate) fn wire_arguments(message: &Message, id: &str, args: &Value) -> String {
    if args.is_string()
        && matches!(
            message.stop_reason,
            Some(StopReason::Length | StopReason::Aborted)
        )
    {
        return "{}".into();
    }
    if let Some(raw) = message
        .replay
        .as_ref()
        .and_then(|r| r.raw_arguments.get(id))
    {
        return raw.clone();
    }
    match args {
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
    fn replay_phases_accept_integer_keys_and_reject_invalid_indices() {
        use serde::de::value::{Error, MapDeserializer};
        let map = MapDeserializer::<_, Error>::new([(3_usize, "commentary")].into_iter());
        assert_eq!(
            deserialize_phases(map).unwrap(),
            [(3, "commentary".into())].into()
        );

        for key in ["-1", "unknown", "18446744073709551616"] {
            let map = MapDeserializer::<_, Error>::new([(key, "commentary")].into_iter());
            assert!(deserialize_phases(map).is_err(), "accepted index {key}");
        }
    }

    #[test]
    fn a_call_cut_short_is_sent_with_valid_arguments() {
        let mut message = Message::assistant(&"test/model".parse().unwrap());
        for stop in [StopReason::Length, StopReason::Aborted] {
            message.stop_reason = Some(stop);
            let cut = Value::String(r#"{"command":"#.into());
            assert_eq!(wire_arguments(&message, "a", &cut), "{}", "{stop:?}");
            let whole = serde_json::json!({"command":"ls"});
            assert_eq!(wire_arguments(&message, "a", &whole), r#"{"command":"ls"}"#);
        }
    }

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
