use crate::config::{harn_home, home_dir};
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs,
    io::{BufRead, BufReader, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub const PROMPT: &str = include_str!("prompt.md");

const TOOLS: [&str; 4] = ["read", "write", "edit", "bash"];

/// A saved prompt, with its built-in part as it is for these tools.
pub(crate) fn for_tools(system: &str, tools: &[&str]) -> String {
    for set in 0..1 << TOOLS.len() {
        let had: Vec<_> = (0..TOOLS.len())
            .filter(|i| set & (1 << i) != 0)
            .map(|i| TOOLS[i])
            .collect();
        if let Some(rest) = system.strip_prefix(&base_prompt(&had)) {
            return base_prompt(tools) + rest;
        }
    }
    system.into()
}

/// The built-in prompt for these tools: it speaks only of those the model has.
pub(crate) fn base_prompt(tools: &[&str]) -> String {
    let has = |name: &str| tools.contains(&name);
    let mut prompt = PROMPT.to_string();
    if TOOLS.into_iter().all(has) {
        return prompt;
    }
    prompt = prompt.replace(
        "You have four tools:\n",
        if tools.is_empty() {
            "You have no tools: answer from the conversation alone.\n"
        } else if TOOLS.into_iter().any(has) {
            "You have these tools:\n"
        } else {
            ""
        },
    );
    let mut drop = |from: &str, to: &str| {
        if let Some(start) = prompt.find(from)
            && let Some(len) = prompt[start..].find(to)
        {
            prompt.replace_range(start..start + len + to.len(), "");
        }
    };
    for name in TOOLS.into_iter().filter(|name| !has(name)) {
        drop(&format!("- {name}: "), "\n");
    }
    if !(has("edit") && has("write")) {
        drop("Prefer edit over write", ". ");
    }
    if !has("bash") {
        drop("Verify changes by running", "claiming success. ");
        drop(" Use harn skills to locate", "on demand.");
    }
    prompt
}

fn command(cwd: &Path, exe: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(exe)
        .args(args)
        .current_dir(cwd)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

const LIMIT: u64 = 64 * 1024;

// Pin each directory descriptor, so a concurrent rename cannot substitute a link.
fn regular(root: &Path, path: &Path) -> Option<fs::File> {
    use nix::fcntl::{OFlag, openat};
    use nix::sys::stat::Mode;
    let flags = OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK;
    let dir_flags = flags | OFlag::O_DIRECTORY;
    let mut dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(dir_flags.bits())
        .open(root)
        .ok()?;
    let relative = path.strip_prefix(root).ok()?;
    let mut components = relative.components().peekable();
    while let Some(std::path::Component::Normal(name)) = components.next() {
        let last = components.peek().is_none();
        let fd = openat(
            &dir,
            Path::new(name),
            if last { flags } else { dir_flags },
            Mode::empty(),
        )
        .ok()?;
        dir = fs::File::from(fd);
        if last {
            return dir.metadata().ok()?.is_file().then_some(dir);
        }
    }
    None
}

fn instruction(root: &Path, path: &Path) -> Option<String> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = regular(root, path)?;
    if file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    (text.len() <= LIMIT as usize).then_some(text)
}

fn instructions(root: &Path, dir: &Path) -> Option<(PathBuf, String)> {
    ["AGENTS.md", "CLAUDE.md"].into_iter().find_map(|name| {
        let path = dir.join(name);
        instruction(root, &path).map(|s| (path, s))
    })
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub scope: &'static str,
    pub shadowed_by: Option<PathBuf>,
}

fn skill(root: &Path, path: PathBuf, scope: &'static str) -> Option<Skill> {
    let mut lines = BufReader::new(regular(root, &path)?.take(LIMIT + 1)).lines();
    if lines.next()?.ok()?.trim() != "---" {
        return None;
    }
    let mut name = None;
    let mut description = String::new();
    let mut multiline = false;
    let mut closed = false;
    for line in lines {
        let line = line.ok()?;
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if multiline && line.starts_with(char::is_whitespace) {
            if !description.is_empty() {
                description.push(' ');
            }
            description.push_str(line.trim());
            continue;
        }
        multiline = false;
        if let Some(v) = line.strip_prefix("name:") {
            name = Some(v.trim().trim_matches(['"', '\'']).to_owned());
        }
        if let Some(v) = line.strip_prefix("description:") {
            multiline = matches!(v.trim(), "|" | ">" | "|-" | ">-");
            if !multiline {
                description = v.trim().trim_matches(['"', '\'']).to_owned();
            }
        }
    }
    if !closed {
        return None;
    }
    Some(Skill {
        name: name.filter(|s| {
            !s.is_empty() && !s.contains(char::is_whitespace) && !s.contains(char::is_control)
        })?,
        scope,
        shadowed_by: None,
        description,
        path,
    })
}

fn project_dirs<'a>(cwd: &'a Path, root: Option<&Path>) -> Vec<&'a Path> {
    let root = root.filter(|root| cwd.starts_with(root)).unwrap_or(cwd);
    let mut dirs = Vec::new();
    for dir in cwd.ancestors() {
        dirs.push(dir);
        if dir == root {
            break;
        }
    }
    dirs.reverse();
    dirs
}

fn discover_skills(dirs: &[&Path]) -> Vec<Skill> {
    let mut skills = BTreeMap::<String, Vec<Skill>>::new();
    let mut roots = vec![];
    if let Ok(home) = home_dir() {
        for name in [".claude/skills", ".agents/skills"] {
            roots.push((home.clone(), home.join(name), "user"));
        }
        // Codex keeps user skills in $CODEX_HOME/skills (default ~/.codex/skills).
        let codex = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".codex"));
        roots.push((codex.clone(), codex.join("skills"), "user"));
    }
    if let Some(project) = dirs.first() {
        for name in [".claude/skills", ".agents/skills"] {
            roots.extend(
                dirs.iter()
                    .map(|dir| (project.to_path_buf(), dir.join(name), "project")),
            );
        }
    }
    for (base, root, scope) in roots {
        if !root
            .ancestors()
            .take_while(|p| *p != base)
            .all(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
        {
            continue;
        }
        if let Ok(entries) = fs::read_dir(root) {
            let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if let Some(s) = skill(&base, path.join("SKILL.md"), scope) {
                    skills.entry(s.name.clone()).or_default().push(s);
                }
            }
        }
    }
    let mut list = Vec::new();
    for mut matches in skills.into_values() {
        let winner = matches.pop().expect("group contains a skill");
        for s in &mut matches {
            s.shadowed_by = Some(winner.path.clone());
        }
        list.push(winner);
        list.extend(matches);
    }
    list
}

pub fn skills(cwd: &Path) -> Vec<Skill> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let root = command(&cwd, "git", &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    discover_skills(&project_dirs(&cwd, root.as_deref()))
}

const SKILL_INDEX_BYTES: usize = 2048;

fn skill_index(skills: &[Skill]) -> String {
    let mut index = String::new();
    let active = skills.iter().filter(|s| s.shadowed_by.is_none());
    let count = active.clone().count();
    for (i, skill) in active.enumerate() {
        let description: String = skill.description.chars().take(160).collect();
        let line = format!("- {}: {}\n", skill.name, description);
        let tail = format!("+{} more, run harn skills\n", count - i);
        if index.len() + line.len() + tail.len() > SKILL_INDEX_BYTES {
            index.push_str(&tail);
            break;
        }
        index.push_str(&line);
    }
    index
}

pub fn expand_skill(cwd: &Path, text: &str) -> Option<String> {
    let (command, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let name = command.strip_prefix('/')?;
    if crate::customization::is_builtin(command) {
        return None;
    }
    let skill = skills(cwd).into_iter().find(|s| s.name == name)?;
    let mut instruction = format!(
        "Use the skill {name} ({}): read its SKILL.md first",
        skill.path.display()
    );
    if !args.trim().is_empty() {
        instruction.push('\n');
        instruction.push_str(args.trim());
    }
    Some(instruction)
}

/// Largest project-notes file loaded into the freehand prompt, in bytes.
pub const NOTES_LIMIT: u64 = 8 * 1024;

/// Where the model keeps notes for the project that contains `cwd` (the Git
/// root, else `cwd`). They live under harn's home, never in the repository, so
/// a checkout cannot plant them.
pub fn notes_path(cwd: &Path) -> std::io::Result<PathBuf> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let root = command(&cwd, "git", &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .unwrap_or(cwd);
    let name = format!("{}.md", crate::session::slug(&root));
    Ok(harn_home()?.join("notes").join(name))
}

/// The project notes as a prompt block, or nothing when the file is missing or
/// empty. Notes past `NOTES_LIMIT` bytes are cut with a note to shorten them.
pub fn notes_block(path: &Path) -> String {
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
    else {
        return String::new();
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.take(NOTES_LIMIT + 1).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let truncated = bytes.len() as u64 > NOTES_LIMIT;
    bytes.truncate(NOTES_LIMIT as usize);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        // Drop a character split by the cut.
        text = text.trim_end_matches('\u{fffd}').to_owned();
        text.push_str("\n[harn] truncated at 8 KiB; shorten this file.");
    }
    if text.trim().is_empty() {
        return String::new();
    }
    format!(
        "\n\n<project-notes path=\"{}\">\n{}\n</project-notes>",
        path.display(),
        text.trim_end()
    )
}

pub fn system_prompt(cwd: &Path) -> String {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let root = command(&cwd, "git", &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    let date = command(&cwd, "date", &["+%Y-%m-%d"]).unwrap_or_else(|| "unknown".into());
    let dirs = project_dirs(&cwd, root.as_deref());
    let mut prompt = format!("{PROMPT}\n<skills>\n");
    prompt.push_str(&skill_index(&discover_skills(&dirs)));
    prompt.push_str("</skills>\n<project_instructions>\n");
    if let Ok(home) = harn_home()
        && let global = home.join("AGENTS.md")
        && let Some(content) = instruction(&home, &global)
    {
        let _ = writeln!(prompt, "## {}\n{content}", global.display());
    }
    for dir in &dirs {
        if let Some((path, content)) = instructions(dirs[0], dir) {
            let _ = writeln!(prompt, "## {}\n{content}", path.display());
        }
    }
    let _ = writeln!(
        prompt,
        "</project_instructions>\n<environment>\ncwd: {}\nOS: {}\ndate: {date}\ngit repo: {}\n</environment>",
        cwd.display(),
        std::env::consts::OS,
        if root.is_some() { "yes" } else { "no" }
    );
    prompt
}

/// Largest image file attached from a prompt; its base64 form stays under 5 MiB.
const IMAGE_BYTES: u64 = 3 * 1024 * 1024 + 768 * 1024;

/// Paths after an `@` that starts a word: `@shot.png`, or `@"my shot.png"` when it has spaces.
fn mentions(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let quoted = rest
            .strip_prefix("@\"")
            .and_then(|path| path.split_once('"'))
            .filter(|(path, _)| !path.is_empty() && !path.contains('\n'));
        if let Some((path, after)) = quoted {
            found.push(path);
            rest = after;
        }
        let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if quoted.is_none()
            && let Some(path) = word.strip_prefix('@')
        {
            found.push(path.trim_end_matches([',', ';', ':', '.', ')', '!', '?']));
        }
        rest = after.trim_start();
    }
    found
}

/// Image blocks for each `@path` in the prompt that names a png, jpeg, gif or webp file.
pub fn prompt_images(cwd: &Path, text: &str) -> std::io::Result<Vec<crate::message::Block>> {
    use base64::Engine;
    let mut blocks = Vec::new();
    for path in mentions(text) {
        let Some((_, ext)) = path.rsplit_once('.') else {
            continue;
        };
        let media_type = match ext.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => continue,
        };
        let path = match (path.strip_prefix("~/"), home_dir()) {
            (Some(rest), Ok(home)) => home.join(rest),
            _ => cwd.join(path),
        };
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.len() > IMAGE_BYTES {
            return Err(std::io::Error::other(format!(
                "{} is larger than 3.75 MiB",
                path.display()
            )));
        }
        blocks.push(crate::message::Block::Image {
            media_type: media_type.into(),
            data: base64::engine::general_purpose::STANDARD.encode(fs::read(&path)?),
        });
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_names_only_the_tools_there_are() {
        assert_eq!(base_prompt(&["read", "write", "edit", "bash"]), PROMPT);
        for (tools, missing) in [
            (&["read"][..], &["bash", "Prefer edit", "- write:"][..]),
            (
                &["bash"],
                &["- read:", "- write:", "- edit:", "Prefer edit"],
            ),
            (&[], &["You have four", "- ", "bash"]),
        ] {
            let prompt = base_prompt(tools);
            for text in missing {
                assert!(!prompt.contains(text), "{tools:?} {text}: {prompt}");
            }
            for tool in tools {
                assert!(prompt.contains(&format!("- {tool}: ")), "{prompt}");
            }
            assert!(!prompt.contains("four tools") && !prompt.contains("  "));
            assert_eq!(for_tools("Mine.", tools), "Mine.");
            // A resumed session keeps the rest of its prompt.
            let saved = format!("{prompt} Be brief.");
            assert_eq!(for_tools(&saved, tools), saved);
            assert_eq!(for_tools(&saved, &TOOLS), format!("{PROMPT} Be brief."));
        }
    }

    #[test]
    fn mentions_start_a_word_and_quotes_keep_spaces() {
        assert_eq!(
            mentions("@a.png, (@b) me@c.png\n@~/d.gif) @\"my shot.png\". @\"\" @\"open e.png @"),
            ["a.png", "~/d.gif", "my shot.png", "\"\"", "\"open", ""]
        );
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("my shot.png"), "png").unwrap();
        let images = prompt_images(dir.path(), "see @\"my shot.png\", not @my shot.png");
        assert_eq!(images.unwrap().len(), 1);
    }

    #[test]
    fn discovery_skips_links_oversize_and_incomplete_headers() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("AGENTS.md"), "outside").unwrap();
        symlink(outside.path(), dir.path().join("linked")).unwrap();
        assert!(instructions(dir.path(), &dir.path().join("linked")).is_none());
        symlink(
            outside.path().join("AGENTS.md"),
            dir.path().join("AGENTS.md"),
        )
        .unwrap();
        assert!(instructions(dir.path(), dir.path()).is_none());
        fs::write(dir.path().join("CLAUDE.md"), vec![b'x'; LIMIT as usize + 1]).unwrap();
        assert!(instructions(dir.path(), dir.path()).is_none());
        let path = dir.path().join("SKILL.md");
        fs::write(&path, "---\nname: truncated\n").unwrap();
        assert!(skill(dir.path(), path, "project").is_none());
    }

    #[test]
    fn project_paths_and_skill_frontmatter() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("a/b");
        assert_eq!(
            project_dirs(&child, Some(dir.path())),
            vec![dir.path(), child.parent().unwrap(), child.as_path()]
        );
        assert_eq!(project_dirs(&child, None), vec![child.as_path()]);
        fs::write(dir.path().join("CLAUDE.md"), "fallback").unwrap();
        assert_eq!(instructions(dir.path(), dir.path()).unwrap().1, "fallback");
        fs::write(dir.path().join("AGENTS.md"), "preferred").unwrap();
        assert_eq!(instructions(dir.path(), dir.path()).unwrap().1, "preferred");
        let path = dir.path().join("SKILL.md");
        fs::write(
            &path,
            "---\nname: test-skill\ndescription: >-\n  First line.\n  Second line.\n---\nBody",
        )
        .unwrap();
        let entry = skill(dir.path(), path.clone(), "project").unwrap();
        assert_eq!(entry.name, "test-skill");
        assert_eq!(entry.description, "First line. Second line.");
        assert_eq!(entry.path, path);
    }
    #[test]
    fn skill_ignores_body_and_skips_linked_directory() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let path = outside.path().join("example/SKILL.md");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let mut data = b"---\nname: bounded-test-example\ndescription: useful\n---\n".to_vec();
        data.extend(vec![0xff; LIMIT as usize + 1]);
        fs::write(&path, data).unwrap();
        assert_eq!(
            skill(outside.path(), path, "user").unwrap().description,
            "useful"
        );
        fs::create_dir(dir.path().join(".agents")).unwrap();
        symlink(outside.path(), dir.path().join(".agents/skills")).unwrap();
        assert!(
            !discover_skills(&[dir.path()])
                .iter()
                .any(|s| s.name == "bounded-test-example")
        );
    }
}
