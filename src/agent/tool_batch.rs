use super::*;
use serde_json::Value;
use std::thread::{ScopedJoinHandle, scope};

enum Execution<'scope> {
    Skipped,
    Complete(ToolOutput),
    Reading(ScopedJoinHandle<'scope, ToolOutput>),
}

pub(super) fn run<'a>(
    batch: &[(String, String, Value)],
    lookup: impl Fn(&str) -> Option<&'a dyn Tool>,
    read: Option<&(dyn Tool + Sync)>,
    ctx: &ToolCtx,
    session: Option<&Session>,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<Vec<Option<ToolOutput>>, ProviderError> {
    scope(|scope| {
        let mut work = Vec::with_capacity(batch.len());
        for (id, name, args) in batch {
            if ctx.cancel.load(Ordering::Acquire) {
                work.push(Execution::Skipped);
                continue;
            }
            on(AgentEvent::ToolStart {
                id: id.clone(),
                name: name.clone(),
                args: args.clone(),
            });
            let execution = if ctx.cancel.load(Ordering::Acquire) {
                Execution::Complete(ToolOutput::error("cancelled"))
            } else if !args.is_object() {
                Execution::Complete(ToolOutput::error(
                    "invalid JSON tool arguments (expected an object)",
                ))
            } else if let Some(tool) = lookup(name) {
                if let Some(session) = session {
                    session.tool_started(id).map_err(storage_error)?;
                }
                if let Some(read) = read {
                    Execution::Reading(scope.spawn(move || {
                        if ctx.cancel.load(Ordering::Acquire) {
                            ToolOutput::error("cancelled")
                        } else {
                            read.run(args, ctx)
                        }
                    }))
                } else {
                    Execution::Complete(tool.run(args, ctx))
                }
            } else {
                Execution::Complete(ToolOutput::error(format!("unknown tool: {name}")))
            };
            work.push(execution);
        }
        Ok(work
            .into_iter()
            .map(|execution| match execution {
                Execution::Skipped => None,
                Execution::Complete(output) => Some(output),
                Execution::Reading(worker) => Some(worker.join().expect("read worker panicked")),
            })
            .collect())
    })
}
