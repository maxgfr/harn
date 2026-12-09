use super::{Tool, ToolCtx, ToolOutput, arg, spec};
use crate::provider::ToolSpec;
use serde_json::{Value, json};
use std::fs;

pub struct Write;

impl Tool for Write {
    fn spec(&self) -> ToolSpec {
        spec(
            "write",
            "Create or replace a file, creating parent directories.",
            json!({"path":{"type":"string"},"content":{"type":"string"}}),
            &["path", "content"],
        )
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        if let Some(policy) = &ctx.sandbox {
            return policy.file_tool("write", args, ctx);
        }
        (|| -> Result<ToolOutput, String> {
            let path = ctx.resolve(arg(args, "path")?)?;
            let content = arg(args, "content")?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let created = super::atomic::replace(&path, content.as_bytes(), None)
                .map_err(|e| e.to_string())?;
            let mut out = ToolOutput::ok(format!(
                "Wrote {} bytes to {}",
                content.len(),
                path.display()
            ));
            out.metadata = Some(json!({"type":if created{"create"}else{"update"}}));
            Ok(out)
        })()
        .unwrap_or_else(ToolOutput::error)
    }
}
