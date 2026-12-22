//! Native tool permission rules. A check also identifies the file target to open.
use crate::{config::home_dir, hooks::projection::Call, tools::ToolCtx, words::words};
use regex_lite::Regex;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    pub allow: Vec<String>,
    pub ask: Vec<String>,
    pub deny: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Default)]
pub(crate) enum Decision {
    #[default]
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Default)]
pub(crate) struct Rules(Vec<Rule>);

#[derive(Debug)]
struct Rule {
    tool: String,
    pattern: Pattern,
    decision: Decision,
}

#[derive(Debug)]
enum Pattern {
    All,
    Bash { argv: Vec<String>, prefix: bool },
    File { anchor: PathBuf, glob: Regex },
}

#[derive(Default)]
pub(crate) struct Check {
    pub decision: Decision,
    pub bash_preapproved: bool,
    pub target: Option<PathBuf>,
}

// Resolve the actual path before normalizing '..'. Missing components may only be
// plain names. A dangling symlink or an inaccessible ancestor is never a new file.
pub(crate) fn target(path: &Path) -> io::Result<PathBuf> {
    let mut existing = path;
    let mut suffix = vec![];
    loop {
        match existing.canonicalize() {
            Ok(mut parent) => {
                for name in suffix.into_iter().rev() {
                    parent.push(name);
                }
                return Ok(parent);
            }
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && existing
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => {}
            Err(e) => return Err(e),
        }
        let name = existing
            .file_name()
            .ok_or_else(|| io::Error::other("unresolved file path"))?;
        suffix.push(name);
        existing = existing
            .parent()
            .ok_or_else(|| io::Error::other("missing parent"))?;
    }
}

fn lexical(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for c in path.components() {
        if c == Component::ParentDir {
            result.pop();
        } else {
            result.push(c);
        }
    }
    result
}

fn file_pattern(s: &str, settings: &Path) -> Result<Pattern, String> {
    let (mut anchor, pattern) = if let Some(p) = s.strip_prefix("//") {
        (PathBuf::from("/"), p)
    } else if let Some(p) = s.strip_prefix('/') {
        (settings.to_owned(), p)
    } else if let Some(p) = s.strip_prefix("~/") {
        (home_dir().map_err(|e| e.to_string())?, p)
    } else {
        (PathBuf::new(), s.strip_prefix("./").unwrap_or(s))
    };
    if pattern.is_empty()
        || pattern.starts_with(['!', '~'])
        || pattern.contains(['[', ']', '?', '{', '}', '\\'])
        || pattern
            .split('/')
            .any(|c| c.is_empty() || c != "**" && c.contains("**"))
    {
        return Err("unsupported path pattern".into());
    }
    let mut re = String::from(r"\A");
    let mut parts = pattern.split('/').peekable();
    // Resolve the literal prefix in both namespaces, including a symlinked rule directory.
    while parts.peek().is_some_and(|p| !p.contains('*')) {
        anchor.push(parts.next().unwrap());
    }
    while let Some(part) = parts.next() {
        if matches!(part, "." | "..") {
            return Err("relative components after a wildcard are unsupported".into());
        }
        if part == "**" && parts.peek().is_some() {
            re.push_str("(?:[^/]+/)*");
        } else if part == "**" {
            re.push_str("(?s:.*)");
        } else {
            for (i, piece) in part.split('*').enumerate() {
                if i != 0 {
                    re.push_str("[^/]*");
                }
                re.push_str(&regex_lite::escape(piece));
            }
            if parts.peek() == Some(&"**") && parts.clone().count() == 1 {
                re.push_str("(?s:/.*)?");
                break;
            }
            if parts.peek().is_some() {
                re.push('/');
            }
        }
    }
    re.push_str(r"\z");
    Ok(Pattern::File {
        anchor,
        glob: Regex::new(&re).map_err(|e| e.to_string())?,
    })
}

fn indirect(word: &str) -> bool {
    word.contains('/')
        || word.starts_with('-')
        || matches!(
            word,
            "." | "sh"
                | "bash"
                | "dash"
                | "zsh"
                | "ksh"
                | "fish"
                | "ash"
                | "csh"
                | "tcsh"
                | "busybox"
                | "parallel"
                | "chroot"
                | "ssh"
                | "watch"
                | "runuser"
                | "env"
                | "exec"
                | "eval"
                | "command"
                | "builtin"
                | "source"
                | "sudo"
                | "doas"
                | "su"
                | "xargs"
                | "find"
                | "time"
                | "timeout"
                | "nice"
                | "nohup"
                | "setsid"
                | "if"
                | "then"
                | "else"
                | "fi"
                | "while"
                | "until"
                | "for"
                | "case"
                | "select"
                | "function"
                | "coproc"
                | "cd"
                | "pushd"
                | "popd"
                | "export"
                | "unset"
                | "set"
                | "alias"
                | "unalias"
                | "hash"
                | "enable"
                | "trap"
                | "declare"
                | "typeset"
                | "read"
                | "let"
        )
}

fn simple(argv: &[String]) -> Option<&[String]> {
    let mut rest = argv;
    loop {
        let first = rest.first()?;
        if let Some((key, _)) = first.split_once('=') {
            if key.is_empty()
                || key.as_bytes()[0].is_ascii_digit()
                || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || matches!(
                    key,
                    "PATH"
                        | "IFS"
                        | "BASH_ENV"
                        | "ENV"
                        | "CDPATH"
                        | "SHELLOPTS"
                        | "BASHOPTS"
                        | "GIT_EXEC_PATH"
                        | "PYTHONPATH"
                        | "NODE_OPTIONS"
                        | "RUBYOPT"
                )
                || key.starts_with("LD_")
                || key.starts_with("DYLD_")
            {
                return None;
            }
            rest = &rest[1..];
        } else {
            let interpreter = first.starts_with("python")
                || matches!(
                    first.as_str(),
                    "perl" | "ruby" | "node" | "deno" | "bun" | "osascript"
                );
            let inline_code = interpreter
                && rest[1..]
                    .iter()
                    .any(|s| s.starts_with("-c") || s.starts_with("-e") || s == "--eval");
            return (!first.is_empty() && !indirect(first) && !inline_code).then_some(rest);
        }
    }
}

impl Rule {
    fn new(raw: &str, settings: &Path, decision: Decision) -> Result<Self, String> {
        if raw.len() > 4096 || raw.contains(char::is_control) {
            return Err("invalid length or control character".into());
        }
        let (tool, scope) = match raw.split_once('(') {
            None => (raw, None),
            Some((tool, s)) => (
                tool,
                Some(
                    s.strip_suffix(')')
                        .filter(|s| !s.is_empty() && !s.contains(['(', ')']))
                        .ok_or("invalid rule parentheses")?,
                ),
            ),
        };
        if !matches!(tool, "Read" | "Edit" | "MultiEdit" | "Write" | "Bash") {
            return Err("unsupported tool".into());
        }
        let pattern = match scope {
            None => Pattern::All,
            Some(s) if tool == "Bash" => {
                let base = s.strip_suffix(":*").or_else(|| s.strip_suffix(" *"));
                let cmds = words(base.unwrap_or(s), true)?;
                if cmds.len() != 1 || cmds[0].argv[0].is_empty() || cmds[0].argv[0].contains('=') {
                    return Err("expected a literal command or command prefix".into());
                }
                Pattern::Bash {
                    argv: cmds.into_iter().next().unwrap().argv,
                    prefix: base.is_some(),
                }
            }
            Some(s) => file_pattern(s, settings)?,
        };
        Ok(Self {
            tool: tool.into(),
            pattern,
            decision,
        })
    }

    fn applies(&self, tool: &str) -> bool {
        self.tool == tool || self.tool == "Edit" && matches!(tool, "Write" | "MultiEdit")
    }
}

fn unclassified<'a>(rules: impl Iterator<Item = &'a Rule>, raw: &str) -> Decision {
    let literal = raw.replace(['\'', '"', '\\'], "");
    let tokens: Vec<_> = literal
        .split(|c: char| c.is_whitespace() || "|&;<>()`".contains(c))
        .filter(|s| !s.is_empty())
        .collect();
    rules
        .filter(|r| {
            r.decision != Decision::Allow
                && match &r.pattern {
                    Pattern::All => true,
                    Pattern::Bash { argv, .. } => {
                        tokens.windows(argv.len()).any(|words| words == argv)
                    }
                    Pattern::File { .. } => false,
                }
        })
        .map(|r| r.decision)
        .max()
        .unwrap_or_default()
}

fn bash_decision<'a>(rules: impl Iterator<Item = &'a Rule> + Clone, command: &str) -> Check {
    let Ok(commands) = words(command, true) else {
        return Check {
            decision: unclassified(rules, command),
            ..Check::default()
        };
    };
    let mut check = Check {
        bash_preapproved: true,
        ..Check::default()
    };
    for segment in commands {
        let Some(command) = simple(&segment.argv) else {
            check.bash_preapproved = false;
            check.decision = check.decision.max(unclassified(rules.clone(), segment.raw));
            continue;
        };
        let mut allowed = false;
        for rule in rules.clone() {
            let matched = match &rule.pattern {
                Pattern::All => true,
                Pattern::Bash { argv, prefix: true } => command.starts_with(argv),
                Pattern::Bash {
                    argv,
                    prefix: false,
                } => command == argv,
                Pattern::File { .. } => false,
            };
            if matched {
                allowed |= rule.decision == Decision::Allow;
                check.decision = check.decision.max(rule.decision);
            }
        }
        check.bash_preapproved &= allowed;
    }
    check
}

impl Rules {
    pub fn add(&mut self, rules: &Permissions, settings: &Path, file: &Path) -> io::Result<()> {
        for (decision, list) in [
            (Decision::Allow, &rules.allow),
            (Decision::Ask, &rules.ask),
            (Decision::Deny, &rules.deny),
        ] {
            for raw in list {
                self.0.push(Rule::new(raw, settings, decision).map_err(|e| {
                    io::Error::other(format!(
                        "{}: invalid permission rule {raw:?}: {e}",
                        file.display()
                    ))
                })?);
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn check(&self, call: &Call, ctx: &ToolCtx) -> Result<Check, &'static str> {
        let mut rules = self
            .0
            .iter()
            .filter(|r| r.applies(call.claude_name))
            .peekable();
        if rules.peek().is_none() {
            return Ok(Check::default());
        }
        if call.name == "bash" {
            return Ok(bash_decision(
                rules,
                call.native["command"].as_str().unwrap(),
            ));
        }
        let mut decision = Decision::Allow;
        let path = ctx
            .resolve(call.native["path"].as_str().ok_or("missing path")?)
            .map_err(|_| "invalid path")?;
        let resolved = target(&path).map_err(|_| "cannot resolve file permission target")?;
        let lexical_path = lexical(&path);
        for rule in rules {
            let matched = match &rule.pattern {
                Pattern::All => true,
                Pattern::File { anchor, glob } => {
                    let anchor = ctx.cwd.join(anchor);
                    let matches =
                        |p: &Path, root: &Path| -> Result<bool, &'static str> {
                            match p.strip_prefix(root) {
                                Ok(rel) => Ok(glob
                                    .is_match(rel.to_str().ok_or("non-UTF-8 permission target")?)),
                                Err(_) => Ok(false),
                            }
                        };
                    let anchor_real =
                        target(&anchor).map_err(|_| "cannot resolve permission root")?;
                    let actual = matches(&resolved, &anchor_real)?;
                    actual
                        || (rule.decision != Decision::Allow
                            && matches(&lexical_path, &lexical(&anchor))?)
                }
                _ => false,
            };
            if matched {
                decision = decision.max(rule.decision);
            }
        }
        Ok(Check {
            decision,
            target: Some(resolved),
            ..Check::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    fn rules(list: &[(Decision, &str)], settings: &Path) -> Rules {
        Rules(
            list.iter()
                .map(|(d, s)| Rule::new(s, settings, *d).unwrap())
                .collect(),
        )
    }

    #[test]
    fn rejects_invalid_rules_at_load() {
        for s in [
            "bash",
            "Read()",
            "Write(foo",
            "WebFetch",
            "Bash(git * push)",
            "Bash(git && echo)",
            "Bash(git $HOME)",
            "Bash(git 'broken)",
            "Read(!private)",
            "Read(abc*/../key)",
            "Read([abc])",
            "Edit(a**b)",
        ] {
            assert!(
                Rule::new(s, Path::new("/settings"), Decision::Allow).is_err(),
                "{s}"
            );
        }
        assert!(serde_json::from_value::<Permissions>(json!({"order":[]})).is_err());
    }

    #[test]
    fn bash_uses_literal_argv_and_conservative_compound_decisions() {
        use Decision::*;
        let d = tempfile::tempdir().unwrap();
        let ctx = ToolCtx::new(d.path().into(), Default::default());
        let check = |rules: &Rules, command: &str| {
            let call = Call::new("bash", &json!({"command":command}), &ctx).unwrap();
            rules.check(&call, &ctx).unwrap().decision
        };
        let mixed = rules(
            &[
                (Allow, "Bash"),
                (Ask, "Bash(git push:*)"),
                (Deny, "Bash(git push origin main)"),
                (Deny, "Bash(echo 'two words')"),
            ],
            d.path(),
        );
        for (command, want) in [
            ("git push", Ask),
            ("git push origin", Ask),
            ("git pushx origin", Allow),
            ("LC_ALL=C git 'push' origin main", Deny),
            ("LC_ALL='C' git status", Allow),
            ("'FOO=val' git status", Allow),
            (r"FOO\=val git status", Allow),
            ("echo two words", Allow),
            ("echo \"two words\"", Deny),
            ("echo 'a && b'", Allow),
            ("echo x | git push origin main", Deny),
            ("echo x && echo y", Allow),
            ("bash -c 'anything'", Allow),
            ("PATH=/bin git status", Allow),
            ("cat < input", Allow),
            ("echo $(date)", Allow),
        ] {
            assert_eq!(check(&mixed, command), want, "{command}");
        }
        let ask = rules(&[(Ask, "Bash(npm run test *)")], d.path());
        assert_eq!(check(&ask, "npm run test"), Ask);
        assert_eq!(check(&ask, "npm run tests"), Allow);
        assert_eq!(check(&ask, "sh -c 'echo ok'"), Allow);
        assert_eq!(check(&Rules::default(), "sh -c 'echo ok'"), Allow);
    }

    #[test]
    fn bash_guard_rails_only_restrict_matching_text() {
        use Decision::*;
        let rules = rules(
            &[
                (Deny, "Bash(rm:*)"),
                (Ask, "Bash(git push:*)"),
                (Allow, "Bash(seq:*)"),
                (Allow, "Bash(tail:*)"),
            ],
            Path::new("/"),
        );
        for (command, decision, approved) in [
            ("seq 1 60000 | tail -1", Allow, true),
            ("seq 1 9 | cat", Allow, false),
            ("cd src && cargo test", Allow, false),
            ("./gradlew test", Allow, false),
            ("find . -name x", Allow, false),
            ("python -c 'print(1)'", Allow, false),
            ("cd src && rm -rf build", Deny, false),
            ("bash -c \"git push\"", Ask, false),
            ("sh -c 'git push && rm f'", Deny, false),
            ("echo $(git push)", Ask, false),
            ("echo $(date) && rm build", Deny, false),
            ("bash -c 'git remote push'", Allow, false),
            ("cd src && echo rm", Allow, false),
            ("cd $DIR && \\rm -rf build", Deny, false),
        ] {
            let check = bash_decision(rules.0.iter(), command);
            assert_eq!(
                (check.decision, check.bash_preapproved),
                (decision, approved),
                "{command}"
            );
        }
        for decision in [Ask, Deny, Allow] {
            let bare = Rule::new("Bash", Path::new("/"), decision).unwrap();
            let check = bash_decision([&bare].into_iter(), "echo $(date)");
            assert_eq!(check.decision, decision);
            assert!(!check.bash_preapproved);
        }
    }

    #[test]
    fn file_rules_cover_anchors_globs_and_new_files_through_links() {
        use Decision::*;
        let d = tempfile::tempdir().unwrap();
        let settings = d.path().canonicalize().unwrap();
        let cwd = settings.join("work");
        fs::create_dir_all(cwd.join("secrets")).unwrap();
        symlink(cwd.join("secrets"), cwd.join("alias")).unwrap();
        let ctx = ToolCtx::new(cwd.clone(), Default::default());
        let absolute = format!("Write(/{}/other/**)", settings.display());
        let rules = rules(
            &[
                (Allow, "Write"),
                (Ask, "Write(./*.md)"),
                (Deny, "Edit(./secrets/**)"),
                (Deny, "Read(~/.ssh/**)"),
                (Deny, "Write(/settings.txt)"),
                (Deny, &absolute),
                (Deny, "Read(src/**/key*.txt)"),
            ],
            &settings,
        );
        for (tool, path, want) in [
            ("write", "public.md", Ask),
            ("write", "nested/public.md", Allow),
            ("write", "alias/new/leaf", Deny),
            ("write", "./secrets/new", Deny),
            ("read", "~/.ssh/new", Deny),
            ("write", "../settings.txt", Deny),
            ("write", "../other/file", Deny),
            ("read", "src/key.txt", Deny),
            ("read", "src/a/b/key1.txt", Deny),
            ("read", "src/a/b/key1.txt.bak", Allow),
        ] {
            let args = if tool == "read" {
                json!({"path":path})
            } else {
                json!({"path":path,"content":"ok"})
            };
            let call = Call::new(tool, &args, &ctx).unwrap();
            assert_eq!(rules.check(&call, &ctx).unwrap().decision, want, "{path}");
        }
        symlink(&cwd, cwd.join("secrets/out")).unwrap();
        let read = Call::new(
            "write",
            &json!({"path":"secrets/out/new","content":"ok"}),
            &ctx,
        )
        .unwrap();
        assert_eq!(rules.check(&read, &ctx).unwrap().decision, Deny);
    }
}
