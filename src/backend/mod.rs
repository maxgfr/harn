pub mod claude_code;

use crate::provider::Provider;

pub enum Backend {
    Native(Box<dyn Provider>),
    ClaudeCode(claude_code::ClaudeCode),
}
