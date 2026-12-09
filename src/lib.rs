pub mod agent;
pub mod config;
pub mod context;
pub mod message;
pub mod provider;
pub mod tools;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_MODEL: &str = "anthropic/claude-sonnet-5-5";
