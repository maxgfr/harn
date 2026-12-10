use crate::{message::Usage, provider::Event};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A preview safe to present to the person approving a single native tool call.
/// Rewritten command text, restored paths and file contents stay private.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub reason: String,
}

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
        cost_usd: Option<f64>,
        cost_source: Option<String>,
        session_cost_usd: Option<f64>,
    },
    Compacted {
        messages: usize,
        tokens: u64,
    },
    HookMessage(String),
    PermissionRequired {
        id: String,
        name: String,
        #[serde(default)]
        summary: String,
        reason: String,
    },
    Error(String),
    Retry(String),
}
