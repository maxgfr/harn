use super::{Tool, ToolCtx, ToolOutput, arg, output, spec};
use crate::provider::ToolSpec;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fmt::Write, ops::Range};

pub struct Edit;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Replacement {
    old_text: String,
    new_text: String,
}

fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}

// Map each normalized character back to its original byte range.
type OffsetMap = Vec<(Range<usize>, Range<usize>)>;

fn fuzzy(s: &str) -> (String, OffsetMap) {
    let mut normalized = String::new();
    let mut map = Vec::new();
    let mut offset = 0;
    for line in s.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        for (i, c) in content
            .trim_end_matches([' ', '\t'])
            .char_indices()
            .chain(line.ends_with('\n').then_some((content.len(), '\n')))
        {
            let start = normalized.len();
            normalized.push(match c {
                '‘' | '’' | '‚' | '‛' => '\'',
                '“' | '”' | '„' | '‟' => '"',
                '‐' | '‑' | '‒' | '–' | '—' | '−' => '-',
                _ => c,
            });
            map.push((
                start..normalized.len(),
                offset + i..offset + i + c.len_utf8(),
            ));
        }
        offset += line.len();
    }
    (normalized, map)
}

fn matches(s: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return vec![];
    }
    s.char_indices()
        .filter_map(|(start, _)| {
            s[start..]
                .starts_with(needle)
                .then_some(start..start + needle.len())
        })
        .collect()
}

fn locate(original: &str, needle: &str) -> Result<Range<usize>, String> {
    if needle.is_empty() {
        return Err("oldText must not be empty".into());
    }
    let mut found = matches(original, needle);
    if found.is_empty() {
        let (haystack, map) = fuzzy(original);
        let (needle, _) = fuzzy(needle);
        found = matches(&haystack, &needle)
            .into_iter()
            .filter(|r| {
                (r.start == 0 || haystack[..r.start].ends_with('\n'))
                    && (needle.ends_with('\n')
                        || r.end == haystack.len()
                        || haystack[r.end..].starts_with('\n'))
            })
            .filter_map(|r| {
                let first = map.binary_search_by_key(&r.start, |(n, _)| n.start).ok()?;
                let last = map.binary_search_by_key(&r.end, |(n, _)| n.end).ok()?;
                let mut end = map[last].1.end;
                if !needle.ends_with('\n')
                    && (end == original.len() || original[end..].starts_with([' ', '\t']))
                {
                    // Preserve a complete-line replacement when fuzzy matching stripped whitespace.
                    let rest = &original[end..];
                    let trailing = rest.len() - rest.trim_start_matches([' ', '\t']).len();
                    if rest[trailing..].starts_with('\n') || rest[trailing..].is_empty() {
                        end += trailing;
                    }
                }
                Some(map[first].1.start..end)
            })
            .collect();
    }
    match found.len() {
        0 => Err("oldText not found".into()),
        1 => Ok(found.remove(0)),
        n => Err(format!("oldText matches {n} times, add context")),
    }
}

fn apply(original: &str, edits: &[Replacement]) -> Result<(String, String), String> {
    let (bom, original) = match original.strip_prefix('\u{feff}') {
        Some(s) => ("\u{feff}", s),
        None => ("", original),
    };
    let normalized = lf(original);
    let mut removed = Vec::new();
    for (i, _) in original.match_indices("\r\n") {
        removed.push(i - removed.len());
    }
    let raw = |offset: usize| offset + removed.partition_point(|&cr| cr < offset);

    let mut ranges = Vec::new();
    for e in edits {
        let span = locate(&normalized, &lf(&e.old_text))?;
        let span = raw(span.start)..raw(span.end);
        let mut new = lf(&e.new_text);
        let local = &original[span.start..];
        let first = local
            .find('\n')
            .map(|i| &local[..i])
            .or_else(|| original[..span.start].rfind('\n').map(|i| &original[..i]));
        if first.is_some_and(|s| s.ends_with('\r')) {
            new = new.replace('\n', "\r\n");
        }
        ranges.push((span, new));
    }
    ranges.sort_by_key(|(r, _)| r.start);
    let mut cursor = 0;
    let mut result = String::new();
    let mut summary = String::new();
    for (range, new) in ranges {
        if range.start < cursor {
            return Err("edits overlap".into());
        }
        result.push_str(&original[cursor..range.start]);
        let old_line = original[..range.start]
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1;
        let new_line = result.bytes().filter(|b| *b == b'\n').count() + 1;
        let old_count = original[range.clone()]
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1;
        let new_count = if new.is_empty() {
            0
        } else {
            new.bytes().filter(|b| *b == b'\n').count() + 1
        };
        let _ = writeln!(
            summary,
            "@@ -{old_line},{old_count} +{new_line},{new_count} @@"
        );
        result.push_str(&new);
        cursor = range.end;
    }
    result.push_str(&original[cursor..]);
    Ok((format!("{bom}{result}"), summary))
}

impl Tool for Edit {
    fn spec(&self) -> ToolSpec {
        spec(
            "edit",
            "Replace unique exact snippets in an existing file. All edits match the original file.",
            json!({"path":{"type":"string"},"edits":{"type":"array","items":{"type":"object","properties":{"oldText":{"type":"string"},"newText":{"type":"string"}},"required":["oldText","newText"]}}}),
            &["path", "edits"],
        )
    }

    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        if let Some(policy) = &ctx.sandbox {
            return policy.file_tool("edit", args, ctx);
        }
        output((|| {
            let path = ctx.resolve(arg(args, "path")?)?;
            let edits: Vec<Replacement> = match args.get("edits") {
                Some(Value::String(s)) => {
                    serde_json::from_str(s).map_err(|e| format!("invalid edits: {e}"))?
                }
                Some(v) => {
                    serde_json::from_value(v.clone()).map_err(|e| format!("invalid edits: {e}"))?
                }
                None => vec![Replacement {
                    old_text: arg(args, "oldText")?.into(),
                    new_text: arg(args, "newText")?.into(),
                }],
            };
            if edits.is_empty() {
                return Err("edits must not be empty".into());
            }
            let target = super::atomic::Target::new(&path, ctx.permission_target.as_deref(), false)
                .map_err(|e| e.to_string())?;
            let original = target.read_text().map_err(|e| e.to_string())?;
            let (result, diff) = apply(&original, &edits)?;
            target
                .replace(result.as_bytes(), Some(original.as_bytes()))
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Edited {} ({} replacements)\n{diff}",
                path.display(),
                edits.len()
            ))
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn replacement(old: &str, new: &str) -> Replacement {
        Replacement {
            old_text: old.into(),
            new_text: new.into(),
        }
    }
    #[test]
    fn mixed_endings_and_whole_line_fallback() {
        assert_eq!(
            apply("a\nb\r\nc\n", &[replacement("b", "d\ne")]).unwrap().0,
            "a\nd\r\ne\r\nc\n"
        );
        assert!(apply("let foobar = 1;", &[replacement("foo ", "x")]).is_err());
    }
    #[test]
    fn unique_and_original() {
        assert_eq!(
            apply("a b", &[replacement("a", "b"), replacement("b", "c")])
                .unwrap()
                .0,
            "b c"
        );
    }
    #[test]
    fn not_found_multiple_overlap() {
        assert_eq!(
            apply("abc", &[replacement("x", "y")]).unwrap_err(),
            "oldText not found"
        );
        assert_eq!(
            apply("aaa", &[replacement("aa", "b")]).unwrap_err(),
            "oldText matches 2 times, add context"
        );
        assert_eq!(
            apply("abc", &[replacement("ab", "x"), replacement("bc", "y")]).unwrap_err(),
            "edits overlap"
        );
    }
    #[test]
    fn crlf_bom_and_fuzzy() {
        assert_eq!(
            apply(
                "\u{feff}one\r\ntwo\r\n",
                &[replacement("one\ntwo", "new\nline")]
            )
            .unwrap()
            .0,
            "\u{feff}new\r\nline\r\n"
        );
        assert_eq!(
            apply(
                "“hello”  \n—world\n",
                &[replacement("\"hello\"\n-world", "hello\nworld")]
            )
            .unwrap()
            .0,
            "hello\nworld\n"
        );
        assert!(
            apply("“a”\n“a”", &[replacement("\"a\"", "b")])
                .unwrap_err()
                .contains("2 times")
        );
    }
    #[test]
    fn legacy_and_string() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        fs::write(&path, "abc").unwrap();
        let ctx = ToolCtx::new(dir.path().into(), Default::default());
        assert!(
            !Edit
                .run(&json!({"path":"x","oldText":"a","newText":"x"}), &ctx)
                .is_error
        );
        assert!(
            !Edit
                .run(
                    &json!({"path":"x","edits":"[{\"oldText\":\"bc\",\"newText\":\"y\"}]"}),
                    &ctx
                )
                .is_error
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "xy");
    }
}
