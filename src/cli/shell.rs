//! `!command` at the prompt: the shell without a model turn.
use super::{App, args::Result, hook_status, output};
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};

/// Prints a command's output as it runs, without its terminal controls.
struct Echo {
    filter: harn::terminal::Filter,
    partial: Vec<u8>,
    /// The output ended in the middle of a line.
    open: bool,
}

impl Echo {
    fn push(&mut self, bytes: &[u8]) {
        // An empty read is the end: what is left is not text.
        let end = bytes.is_empty();
        self.partial.extend_from_slice(bytes);
        let valid = match std::str::from_utf8(&self.partial) {
            Err(e) if e.error_len().is_none() && !end => e.valid_up_to(),
            _ => self.partial.len(),
        };
        let text = String::from_utf8_lossy(&self.partial[..valid]).into_owned();
        self.partial.drain(..valid);
        let text = self.filter.push(&text);
        if text.is_empty() {
            return;
        }
        self.open = !text.ends_with('\n');
        let mut out = io::stdout().lock();
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    }
}

impl App {
    /// Run a command typed after `!` without a model turn.
    pub(super) fn shell(&mut self, command: &str) -> Result<()> {
        let signals = self.signals.clone();
        signals.begin();
        let result = self.shell_command(command);
        signals.end();
        result
    }

    fn shell_command(&mut self, command: &str) -> Result<()> {
        let state = Arc::new(Mutex::new(Echo {
            filter: Default::default(),
            partial: vec![],
            open: false,
        }));
        let shared = state.clone();
        let echo = Mutex::new(Box::new(move |bytes: &[u8]| {
            shared.lock().unwrap().push(bytes);
        }) as Box<dyn FnMut(&[u8]) + Send>);
        let (sandbox, network) = (self.sandbox, self.network);
        let agent = self.ensure_agent()?;
        // The Claude CLI confines its own tools; this command is harn's.
        if agent.tool_ctx.sandbox.is_none() {
            agent.tool_ctx.sandbox = sandbox.policy(&agent.tool_ctx, network)?;
        }
        let output = agent.shell(command, echo, &mut hook_status)?;
        let mut echo = state.lock().unwrap();
        echo.push(b"");
        if echo.open {
            println!();
        }
        if output.is_error {
            // The exit status, or why harn stopped the command.
            let mut last = output.content.lines().rev().take(2);
            let status = last.next().unwrap_or("failed");
            let status = last
                .find(|line| line.starts_with("[harn] command "))
                .unwrap_or(status);
            output::status(status)?;
        }
        Ok(())
    }
}
