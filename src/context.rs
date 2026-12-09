use crate::config::{harn_home, home_dir};
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const PROMPT: &str = include_str!("prompt.md");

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

fn instructions(dir: &Path) -> Option<(PathBuf, String)> {
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let path = dir.join(name);
        if let Ok(s) = fs::read_to_string(&path) {
            return Some((path, s));
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

fn skill(path: PathBuf) -> Option<Skill> {
    let content = fs::read_to_string(&path).ok()?;
    let mut lines = content.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut name = None;
    let mut description = String::new();
    let mut multiline = false;
    for line in lines {
        if line.trim() == "---" {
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
    Some(Skill {
        name: name?,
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
    let mut skills = BTreeMap::new();
    let roots = [
        home_dir().join(".claude/skills"),
        home_dir().join(".agents/skills"),
    ]
    .into_iter()
    .chain(dirs.iter().map(|dir| dir.join(".agents/skills")));
    for root in roots {
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                if let Some(s) = skill(entry.path().join("SKILL.md")) {
                    skills.insert(s.name.clone(), s);
                }
            }
        }
    }
    skills.into_values().collect()
}

pub fn skills(cwd: &Path) -> Vec<Skill> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let root = command(&cwd, "git", &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    discover_skills(&project_dirs(&cwd, root.as_deref()))
}

pub fn system_prompt(cwd: &Path) -> String {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let root = command(&cwd, "git", &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    let date = command(&cwd, "date", &["+%Y-%m-%d"]).unwrap_or_else(|| "unknown".into());
    let mut prompt = format!(
        "{PROMPT}\n<environment>\ncwd: {}\nOS: {}\ndate: {date}\ngit repo: {}\n</environment>\n<project_instructions>\n",
        cwd.display(),
        std::env::consts::OS,
        if root.is_some() { "yes" } else { "no" }
    );
    let global = harn_home().join("AGENTS.md");
    if let Ok(content) = fs::read_to_string(&global) {
        let _ = writeln!(prompt, "## {}\n{content}", global.display());
    }
    let dirs = project_dirs(&cwd, root.as_deref());
    for dir in &dirs {
        if let Some((path, content)) = instructions(dir) {
            let _ = writeln!(prompt, "## {}\n{content}", path.display());
        }
    }
    prompt.push_str("</project_instructions>\n<skills>\n");
    for skill in discover_skills(&dirs) {
        let _ = writeln!(
            prompt,
            "- {}: {} ({})",
            skill.name,
            skill.description,
            skill.path.display()
        );
    }
    prompt.push_str("</skills>\n");
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(instructions(dir.path()).unwrap().1, "fallback");
        fs::write(dir.path().join("AGENTS.md"), "preferred").unwrap();
        assert_eq!(instructions(dir.path()).unwrap().1, "preferred");
        let path = dir.path().join("SKILL.md");
        fs::write(
            &path,
            "---\nname: test-skill\ndescription: >-\n  First line.\n  Second line.\n---\nBody",
        )
        .unwrap();
        let entry = skill(path.clone()).unwrap();
        assert_eq!(entry.name, "test-skill");
        assert_eq!(entry.description, "First line. Second line.");
        assert_eq!(entry.path, path);
    }
}
