use super::{Tool, ToolCtx, ToolOutput, arg, number, spec};
use crate::provider::ToolSpec;
use serde_json::{Value, json};
use std::{
    fmt::Write,
    fs::OpenOptions,
    io::{BufRead, BufReader, Read as _},
    os::unix::fs::OpenOptionsExt,
};

pub struct Read;

impl Tool for Read {
    fn concurrent_read(&self) -> Option<&(dyn Tool + Sync)> {
        Some(self)
    }

    fn spec(&self) -> ToolSpec {
        spec(
            "read",
            "Read numbered lines from a text file.",
            json!({"path":{"type":"string"},"offset":{"type":"integer","minimum":1},"limit":{"type":"integer","minimum":1}}),
            &["path"],
        )
    }

    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        read(args, ctx).unwrap_or_else(ToolOutput::error)
    }
}

fn read(args: &Value, ctx: &ToolCtx) -> Result<ToolOutput, String> {
    let path = ctx.resolve(arg(args, "path")?)?;
    let offset = number(args, "offset", 1)?.max(1);
    let limit = number(args, "limit", 2000)?.clamp(1, 2000);
    let file = if let Some(bound) = ctx.permission_target.as_deref() {
        super::atomic::Target::new(&path, Some(bound), false).and_then(|t| t.reader())
    } else {
        OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK)
            .open(&path)
    }
    .map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("read requires a regular file".into());
    }
    const SCAN: u64 = 32 * 1024 * 1024;
    let mut reader = BufReader::new(file.take(SCAN));
    let mut result = String::new();
    let mut suffix = String::new();
    let mut count = 0u64;
    let mut truncated_lines = false;
    let mut lines = Vec::new();
    let mut n = 1;
    while !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
        if ctx.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("read cancelled".into());
        }
        if n >= offset && (n - offset >= limit || result.len() >= 128 * 1024) {
            let _ = writeln!(suffix, "[More lines available; continue with offset {n}]");
            break;
        }
        let mut prefix = vec![];
        let mut overflow = false;
        loop {
            let buf = reader.fill_buf().map_err(|e| e.to_string())?;
            if buf.is_empty() {
                break;
            }
            let newline = buf.iter().position(|&b| b == b'\n');
            let len = newline.unwrap_or(buf.len());
            if n >= offset {
                let take = len.min(8004 - prefix.len());
                prefix.extend_from_slice(&buf[..take]);
                overflow |= take < len;
            }
            reader.consume(len + usize::from(newline.is_some()));
            if newline.is_some() {
                break;
            }
        }
        if n >= offset {
            let text = match std::str::from_utf8(&prefix) {
                Ok(s) => s,
                Err(e) if overflow && e.error_len().is_none() => {
                    std::str::from_utf8(&prefix[..e.valid_up_to()]).unwrap()
                }
                Err(e) => return Err(e.to_string()),
            }
            .trim_end_matches('\r');
            let short: String = text.chars().take(2000).collect();
            let truncated = overflow || short.len() < text.len();
            if ctx.screen_output {
                lines.push(short.clone());
            }
            truncated_lines |= truncated;
            count += 1;
            let _ = writeln!(
                result,
                "{n:6}\t{short}{}",
                if truncated { "…[line truncated]" } else { "" }
            );
        }
        n += 1;
    }
    if reader.get_ref().limit() == 0 {
        suffix.push_str("[File scan limit reached at 32 MiB.]\n");
    }
    if truncated_lines {
        suffix.push_str(
            "[Long lines truncated at 2000 characters; use bash, if you have it, to inspect remaining text.]\n",
        );
    }
    let total_known = reader.get_ref().limit() != 0 && !suffix.starts_with("[More lines");
    result.push_str(&suffix);
    let mut out = ToolOutput::ok(result);
    if ctx.screen_output {
        let mut file =
            json!({"filePath":path,"content":lines.join("\n"),"startLine":offset,"numLines":count});
        if total_known {
            file["totalLines"] = json!(n - 1);
        }
        out.metadata = Some(json!({"file":file,"notices":suffix}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_out_of_page_encoding_and_rejects_special_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x"), b"ok\n\xff").unwrap();
        let ctx = ToolCtx::new(dir.path().into(), Default::default());
        assert!(!Read.run(&json!({"path":"x","limit":1}), &ctx).is_error);
        assert!(Read.run(&json!({"path":"/dev/null"}), &ctx).is_error);
    }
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
