//! Commands the user runs at the prompt with `!`.
use super::*;
use crate::{
    hooks::{ToolEvent, projection::Call},
    tools::{Echo, bash},
};
use serde_json::{Value, json};

/// Characters of output kept from each end for the model.
const SEEN: usize = 4_000;

impl Agent {
    /// Run a command the user typed in the shell, directory and sandbox of the bash tool.
    /// `echo` receives its output as it comes. The model reads the command and a bounded
    /// output with the next prompt, after the hooks that screen submissions and results.
    pub fn shell(
        &mut self,
        command: &str,
        echo: Echo,
        on: &mut dyn FnMut(AgentEvent),
    ) -> Result<ToolOutput, ProviderError> {
        self.tool_ctx.cancel = self.cancel.clone();
        self.tool_ctx.cwd = self.cwd.clone();
        let args = json!({"command":command,"timeout_s":86400});
        let mut typed = format!("!{command}");
        let mut call = None;
        if matches!(self.backend, Backend::Native(_)) {
            self.begin_native(on)?;
            let vote = self.hook(
                HookEvent::UserPromptSubmit,
                json!({"prompt":typed}),
                None,
                on,
            )?;
            vote.require_accept()?;
            if let Some(text) = vote.rewrite.as_ref().and_then(Value::as_str) {
                typed = text.to_owned();
            }
            let bash = Call::new("bash", &args, &self.tool_ctx).map_err(ProviderError::new)?;
            call = Some(bash).filter(|call| self.hooks.screens(call));
        }
        self.record_prompt(&typed)?;
        self.tool_ctx.screen_output = call.is_some();
        self.tool_ctx.echo = Some(echo);
        let start = std::time::Instant::now();
        let output = bash::Bash.run(&args, &self.tool_ctx);
        self.tool_ctx.echo = None;
        self.tool_ctx.screen_output = false;
        let mut seen = output.clone();
        if let Some(call) = &call {
            let event = ToolEvent {
                id: "shell",
                call,
                result: Some((&output, start.elapsed().as_millis() as u64)),
            };
            let vote = self.hook(HookEvent::PostToolUse, json!({}), Some(event), on)?;
            vote.screen(&mut seen);
        }
        bash::limit_preview(&mut seen.content, SEEN);
        self.note(&format!(
            "The user ran a command at the prompt:\n{typed}\n{}",
            seen.content
        ))?;
        Ok(output)
    }
}
