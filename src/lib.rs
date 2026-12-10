pub mod agent;
pub mod auth;
pub mod backend;
pub mod config;
pub mod context;
pub mod history;
pub mod hooks;
pub mod message;
pub mod pricing;
pub mod provider;
pub mod sandbox;
pub mod session;
pub mod terminal;
pub mod tools;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_MODEL: &str = "anthropic/claude-sonnet-5-5";

pub mod customization;
pub mod permissions;
mod words;
