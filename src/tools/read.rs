use super::{Tool, ToolCtx, ToolOutput, arg, number, output, spec};
use crate::provider::ToolSpec;
use serde_json::{Value, json};
use std::{
    fmt::Write,
    fs::File,
    io::{BufRead, BufReader},
};

pub struct Read;

impl Tool for Read {
    fn spec(&self) -> ToolSpec {
        spec(
            "read",
            "Read numbered lines from a text file.",
            json!({"path":{"type":"string"},"offset":{"type":"integer","minimum":1},"limit":{"type":"integer","minimum":1}}),
            &["path"],
        )
    }

    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        output((|| {
            let path = ctx.resolve(arg(args, "path")?);
            let offset = number(args, "offset", 1)?.max(1);
            let limit = number(args, "limit", 2000)?.max(1);
            let file = File::open(path).map_err(|e| e.to_string())?;
            let mut result = String::new();
            let mut truncated_lines = false;
            for (i, line) in BufReader::new(file).lines().enumerate() {
                let line = line.map_err(|e| e.to_string())?;
                let n = i as u64 + 1;
                if n < offset {
                    continue;
                }
                if n - offset >= limit {
                    let _ = writeln!(result, "[More lines available; continue with offset {n}]");
                    break;
                }
                let mut chars = line.chars();
                let short: String = chars.by_ref().take(2000).collect();
                let truncated = chars.next().is_some();
                truncated_lines |= truncated;
                let _ = writeln!(
                    result,
                    "{n:6}\t{short}{}",
                    if truncated { "…[line truncated]" } else { "" }
                );
            }
            if truncated_lines {
                result.push_str("[Long lines truncated at 2000 characters; use bash to inspect remaining text.]\n");
            }
            Ok(result)
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offset_limit() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x"), "one\ntwo\nthree\n").unwrap();
        let ctx = ToolCtx::new(dir.path().into(), Default::default());
        let r = Read.run(&json!({"path":"x","offset":2,"limit":1}), &ctx);
        assert_eq!(
            r.content,
            "     2\ttwo\n[More lines available; continue with offset 3]\n"
        );
    }
}
