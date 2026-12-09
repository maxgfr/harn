use crate::{message::Usage, provider::Event};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
        context_tokens: Option<u64>,
        status: String,
    },
    Compacted {
        messages: usize,
        tokens: u64,
    },
    HookMessage(String),
    PermissionRequired {
        id: String,
        name: String,
        reason: String,
    },
    Error(String),
    Retry(String),
}
