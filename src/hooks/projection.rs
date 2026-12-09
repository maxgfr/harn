use super::Dialect;
use crate::tools::{ToolCtx, ToolOutput};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "invalid hook tool arguments";

pub(super) fn fields(value: &Value, allowed: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
}
fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or(INVALID)
}
fn nonempty<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    let s = string(v, k)?;
    if s.trim().is_empty() {
        Err(INVALID)
    } else {
        Ok(s)
    }
}
fn optional_positive(v: &Value, k: &str, max: u64) -> Result<()> {
    if v.get(k)
        .is_some_and(|n| !n.as_u64().is_some_and(|n| (1..=max).contains(&n)))
    {
        Err(INVALID)
    } else {
        Ok(())
    }
}

pub(crate) struct Call {
    pub name: String,
    pub native: Value,
    pub(crate) claude_name: &'static str,
    claude: Value,
}
impl Call {
    pub(crate) fn new(name: &str, args: &Value, ctx: &ToolCtx) -> Result<Self> {
        let keys: &[&str] = match name {
            "bash" => &["command", "description", "timeout_s", "run_in_background"],
            "read" => &["path", "offset", "limit"],
            "write" => &["path", "content"],
            "edit" => &["path", "edits", "oldText", "newText", "replace_all"],
            _ => &[],
        };
        if !keys.is_empty()
            && (!fields(args, keys)
                || ["replace_all", "run_in_background"]
                    .iter()
                    .any(|k| args.get(k).is_some_and(|v| v != false)))
        {
            return Err(INVALID);
        }
        let mut native = args.clone();
        let mut claude;
        let kind = match name {
            "bash" => {
                nonempty(args, "command")?;
                optional_positive(args, "timeout_s", 86400)?;
                claude = json!({"command":args["command"]});
                if let Some(n) = args["timeout_s"].as_u64() {
                    claude["timeout"] = (n * 1000).into();
                }
                if args.get("description").is_some() {
                    claude["description"] = string(args, "description")?.into();
                }
                "Bash"
            }
            "read" | "write" | "edit" => {
                let path = ctx.resolve(nonempty(args, "path")?).map_err(|_| INVALID)?;
                claude = json!({"file_path":path});
                match name {
                    "read" => {
                        for k in ["offset", "limit"] {
                            optional_positive(args, k, u64::MAX)?;
                            if let Some(n) = args.get(k) {
                                claude[k] = n.clone();
                            }
                        }
                        "Read"
                    }
                    "write" => {
                        claude["content"] = string(args, "content")?.into();
                        "Write"
                    }
                    _ => {
                        let edits = match args.get("edits") {
                            None => json!([{"oldText":args["oldText"],"newText":args["newText"]}]),
                            Some(Value::String(s)) => {
                                serde_json::from_str(s).map_err(|_| INVALID)?
                            }
                            Some(v) => v.clone(),
                        };
                        let list = edits.as_array().filter(|v| !v.is_empty()).ok_or(INVALID)?;
                        let mut pairs = vec![];
                        for e in list {
                            if !fields(e, &["oldText", "newText", "replace_all"])
                                || e.get("replace_all").is_some_and(|v| v != false)
                            {
                                return Err(INVALID);
                            }
                            let old = string(e, "oldText")?;
                            if old.is_empty() {
                                return Err(INVALID);
                            }
                            pairs.push(json!({"old_string":old,"new_string":string(e,"newText")?}));
                        }
                        native = json!({"path":args["path"],"edits":edits});
                        if pairs.len() == 1 {
                            claude
                                .as_object_mut()
                                .unwrap()
                                .extend(pairs.remove(0).as_object().unwrap().clone());
                            "Edit"
                        } else {
                            claude["edits"] = pairs.into();
                            "MultiEdit"
                        }
                    }
                }
            }
            _ => {
                if !args.is_object() {
                    return Err(INVALID);
                }
                claude = args.clone();
                ""
            }
        };
        Ok(Self {
            name: name.into(),
            native,
            claude_name: kind,
            claude,
        })
    }
    pub(super) fn view(&self, d: Dialect) -> (&str, Value) {
        if d == Dialect::Codex {
            if self.name == "bash" {
                ("Bash", json!({"command":self.native["command"]}))
            } else {
                (&self.name, self.native.clone())
            }
        } else {
            (
                if self.claude_name.is_empty() {
                    &self.name
                } else {
                    self.claude_name
                },
                self.claude.clone(),
            )
        }
    }
    pub(super) fn rewrite(&self, d: Dialect, v: &Value, ctx: &ToolCtx) -> Result<Value> {
        let mut out;
        if d == Dialect::Codex {
            let keys: &[&str] = match self.name.as_str() {
                "bash" => &["command"],
                "read" => &["path", "offset", "limit"],
                "write" => &["path", "content"],
                "edit" => &["path", "edits"],
                _ => return Err(INVALID),
            };
            if !fields(v, keys) {
                return Err(INVALID);
            }
            if self.name == "bash" {
                out = self.native.clone();
                out["command"] = string(v, "command")?.into();
            } else {
                out = v.clone();
            }
            if self.name == "edit"
                && !v["edits"]
                    .as_array()
                    .is_some_and(|list| list.iter().all(|e| fields(e, &["oldText", "newText"])))
            {
                return Err(INVALID);
            }
        } else {
            let keys: &[&str] = match self.claude_name {
                "Read" => &["file_path", "offset", "limit"],
                "Write" => &["file_path", "content"],
                "Edit" => &["file_path", "old_string", "new_string", "replace_all"],
                "MultiEdit" => &["file_path", "edits"],
                "Bash" => &["command", "timeout", "description", "run_in_background"],
                _ => return Err(INVALID),
            };
            if !fields(v, keys) {
                return Err(INVALID);
            }
            out = v.clone();
            let obj = out.as_object_mut().ok_or(INVALID)?;
            if self.name == "bash" {
                if obj.remove("run_in_background").is_some_and(|v| v != false) {
                    return Err(INVALID);
                }
                if let Some(n) = obj.remove("timeout") {
                    let ms = n.as_u64().filter(|n| n % 1000 == 0).ok_or(INVALID)?;
                    obj.insert("timeout_s".into(), (ms / 1000).into());
                }
            } else {
                obj.remove("file_path");
                obj.insert("path".into(), nonempty(v, "file_path")?.into());
                if self.name == "edit" {
                    let entries = if self.claude_name == "Edit" {
                        std::slice::from_ref(v)
                    } else {
                        v["edits"].as_array().ok_or(INVALID)?.as_slice()
                    };
                    let mut pairs = vec![];
                    for e in entries {
                        if self.claude_name == "MultiEdit"
                            && !fields(e, &["old_string", "new_string", "replace_all"])
                        {
                            return Err(INVALID);
                        }
                        if e.get("replace_all").is_some_and(|v| v != false) {
                            return Err(INVALID);
                        }
                        pairs.push(json!({"oldText":string(e,"old_string")?,"newText":string(e,"new_string")?}));
                    }
                    out = json!({"path":v["file_path"],"edits":pairs});
                }
            }
        }
        let checked = Self::new(&self.name, &out, ctx)?;
        if checked.claude_name != self.claude_name {
            return Err(INVALID);
        }
        if let Some(path) = checked.claude.get("file_path") {
            out["path"] = path.clone();
        }
        Ok(out)
    }

    pub(super) fn response(&self, d: Dialect, out: &ToolOutput) -> Value {
        let meta = out.metadata.as_ref().unwrap_or(&Value::Null);
        if d == Dialect::Codex {
            return out.content.clone().into();
        }
        if self.name == "bash" && meta["interrupted"].is_boolean() {
            return json!({"stdout":meta["stdout"],"stderr":"","interrupted":meta["interrupted"],"isImage":false});
        }
        if out.is_error {
            return out.content.clone().into();
        }
        let path = &self.claude["file_path"];
        match self.name.as_str() {
            "read" if meta["file"].is_object() => {
                let mut file = meta["file"].clone();
                file["filePath"] = path.clone();
                json!({"type":"text","file":file})
            }
            "write" => json!({"filePath":path,"type":meta["type"],"message":out.content}),
            "edit" => json!({"filePath":path,"message":out.content}),
            _ => out.content.clone().into(),
        }
    }

    pub(super) fn render(&self, v: &Value, out: &ToolOutput) -> Result<String> {
        const BAD: &str = "invalid replacement tool result";
        let original = self.response(Dialect::Native, out);
        if original.is_string() {
            return v.as_str().map(str::to_owned).ok_or(BAD);
        }
        let meta = out.metadata.as_ref().unwrap_or(&Value::Null);
        match self.name.as_str() {
            "bash"
                if fields(v, &["stdout", "stderr", "interrupted", "isImage"])
                    && v["interrupted"].is_boolean()
                    && v["isImage"] == false =>
            {
                let mut s = string(v, "stdout")?.to_owned();
                s.push_str(string(v, "stderr")?);
                let status = meta["status"].as_str().unwrap_or("");
                if s.ends_with(status) {
                    s.truncate(s.len() - status.len());
                }
                crate::tools::bash::limit_screened_preview(&mut s);
                s.push_str(status);
                Ok(s)
            }
            "write" | "edit"
                if v["filePath"].is_string()
                    && fields(
                        v,
                        if self.name == "write" {
                            &["filePath", "type", "message"]
                        } else {
                            &["filePath", "message"]
                        },
                    )
                    && (self.name != "write" || v["type"] == original["type"]) =>
            {
                Ok(string(v, "message")?.into())
            }
            "read" if v["type"] == "text" && fields(v, &["type", "file"]) => {
                use std::fmt::Write;
                let file = &v["file"];
                if !fields(
                    file,
                    &["filePath", "content", "startLine", "numLines", "totalLines"],
                ) || !file["filePath"].is_string()
                    || !file["numLines"].is_u64()
                    || file.get("totalLines").is_some_and(|n| !n.is_u64())
                {
                    return Err(BAD);
                }
                let start = file["startLine"].as_u64().filter(|n| *n > 0).ok_or(BAD)?;
                let content = string(file, "content")?;
                let mut result = String::new();
                if file["numLines"] != 0 || !content.is_empty() {
                    for (i, line) in content.split('\n').enumerate() {
                        let n = start.checked_add(i as u64).ok_or(BAD)?;
                        if i >= 2000 || result.len() >= 128 * 1024 {
                            let _ = writeln!(
                                result,
                                "[More lines available; continue with offset {n}]"
                            );
                            break;
                        }
                        let short: String = line.chars().take(2000).collect();
                        let _ = writeln!(
                            result,
                            "{n:6}\t{short}{}",
                            if short.len() < line.len() {
                                "…[line truncated]"
                            } else {
                                ""
                            }
                        );
                    }
                }
                result.push_str(meta["notices"].as_str().unwrap_or(""));
                Ok(result)
            }
            _ => Err(BAD),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_and_multiedit_rewrite_the_whole_object() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ToolCtx::new(dir.path().into(), Default::default());
        let pair = json!({"oldText":"x","newText":"y"});
        for n in [1, 2] {
            let original = json!({"path":"item","edits":vec![pair.clone();n]});
            let c = Call::new("edit", &original, &ctx).unwrap();
            let (name, mut projected) = c.view(Dialect::Claude);
            assert_eq!(name, if n == 1 { "Edit" } else { "MultiEdit" });
            assert_eq!(projected["file_path"], json!(dir.path().join("item")));
            if n == 1 {
                projected["new_string"] = json!("é");
            } else {
                projected["edits"][0]["new_string"] = json!("é");
            }
            projected["file_path"] = json!(dir.path().join("other"));
            let rewritten = c.rewrite(Dialect::Claude, &projected, &ctx).unwrap();
            assert_eq!(rewritten["edits"][0]["newText"], "é");
            assert_eq!(rewritten["edits"].as_array().unwrap().len(), n);
            assert_eq!(rewritten["path"], json!(dir.path().join("other")));
            if n == 1 {
                projected["replace_all"] = json!(true);
            } else {
                projected["edits"].as_array_mut().unwrap().pop();
            }
            assert!(c.rewrite(Dialect::Claude, &projected, &ctx).is_err());
            assert_eq!(c.view(Dialect::Codex).0, "edit");
        }
    }
    #[test]
    fn bash_rewrites_preserve_only_unprojected_options() {
        let ctx = ToolCtx::new("/tmp".into(), Default::default());
        let c = Call::new(
            "bash",
            &json!({"command":"echo 1","description":"count","timeout_s":6}),
            &ctx,
        )
        .unwrap();
        assert_eq!(c.view(Dialect::Native).1["timeout"], 6000);
        let replacement = json!({"command":"echo 2"});
        assert_eq!(
            c.rewrite(Dialect::Codex, &replacement, &ctx).unwrap(),
            json!({"command":"echo 2","description":"count","timeout_s":6})
        );
        assert_eq!(
            c.rewrite(Dialect::Claude, &replacement, &ctx).unwrap(),
            replacement
        );
        for ms in [0, 1001, 86401000] {
            assert!(
                c.rewrite(
                    Dialect::Native,
                    &json!({"command":"true","timeout":ms}),
                    &ctx
                )
                .is_err()
            );
        }
        assert!(
            c.rewrite(
                Dialect::Native,
                &json!({"command":"true","run_in_background":true}),
                &ctx
            )
            .is_err()
        );
    }
}
