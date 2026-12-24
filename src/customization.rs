//! Markdown customizations loaded alongside the trust snapshot.
use crate::{
    config::{harn_home, home_dir},
    hooks::trust::{Snapshot, open},
};
use nix::dir::Dir;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const LIMIT: usize = 64 * 1024;
const MAX_COMMANDS: usize = 1024;
pub const BUILTINS: &[&str] = &[
    "/mode",
    "/model",
    "/reasoning",
    "/models",
    "/login",
    "/new",
    "/clear",
    "/verbose",
    "/notes",
    "/sessions",
    "/resume",
    "/rename",
    "/export",
    "/skills",
    "/history",
    "/compact",
    "/undo",
    "/diff",
    "/tools",
    "/help",
    "/quit",
];

pub fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

fn markdown<'a>(path: &Path, bytes: &'a [u8]) -> io::Result<&'a str> {
    if bytes.len() > LIMIT {
        return Err(io::Error::other(format!(
            "{} exceeds 64 KiB",
            path.display()
        )));
    }
    std::str::from_utf8(bytes)
        .map_err(|_| io::Error::other(format!("{} is not UTF-8", path.display())))
}

fn read(file: File, path: &Path) -> io::Result<String> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(format!(
            "{} must be a regular file",
            path.display()
        )));
    }
    let mut bytes = vec![];
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    Ok(markdown(path, &bytes)?.to_owned())
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Debug)]
struct Command {
    path: PathBuf,
    description: String,
    hint: String,
    body: Result<String, String>,
}

impl Command {
    fn parse(path: PathBuf, text: &str) -> Self {
        let mut description = String::new();
        let mut hint = String::new();
        let body = (|| {
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            let mut body = text;
            if text.lines().next().is_some_and(|s| s.trim_end() == "---") {
                let mut lines = text.split_inclusive('\n');
                lines.next();
                let mut closed = false;
                for line in lines.by_ref() {
                    let line = line.trim_end_matches(['\r', '\n']);
                    if line.trim_end() == "---" {
                        closed = true;
                        break;
                    }
                    if line.trim().is_empty() || line.trim_start().starts_with('#') {
                        continue;
                    }
                    let (key, value) = line.split_once(':').ok_or("invalid frontmatter")?;
                    let field = match key {
                        "description" => &mut description,
                        "argument-hint" => &mut hint,
                        _ => return Err(format!("unsupported frontmatter: {key}")),
                    };
                    let v = value.trim();
                    if v.starts_with(['"', '\'']) {
                        let quote = v.chars().next().unwrap();
                        *field = v[1..]
                            .strip_suffix(quote)
                            .ok_or("invalid quoted scalar")?
                            .to_owned();
                    } else {
                        if v.starts_with(['|', '>', '[', '{', '&', '*', '!']) {
                            return Err("expected a single-line scalar".into());
                        }
                        *field = v.to_owned();
                    }
                }
                if !closed {
                    return Err("unclosed frontmatter".into());
                }
                body = &text[text.len() - lines.map(str::len).sum::<usize>()..];
            }
            if body.contains("!`")
                || body.lines().any(|line| {
                    let line = line.trim_start();
                    line.starts_with('!') && !line.starts_with("![") || line.starts_with("```!")
                })
            {
                return Err("shell preprocessing".into());
            }
            Ok(body.to_owned())
        })();
        Self {
            path,
            description,
            hint,
            body,
        }
    }
}

#[derive(Default, Debug)]
pub struct Customization {
    /// SYSTEM.md replaces the mode's base prompt; APPEND_SYSTEM.md parts follow it.
    pub(crate) system: Option<String>,
    pub(crate) append: String,
    commands: BTreeMap<String, Command>,
    notes: Vec<String>,
    count: usize,
}

impl Customization {
    pub(crate) fn load(snap: Option<&Snapshot>, claude: bool) -> io::Result<Self> {
        let native = harn_home()?;
        let native_dir = optional(File::open(&native))?;
        let mut this = Self::default();
        let mut base = None;
        let mut append = Vec::new();
        for project in [false, true] {
            for name in ["SYSTEM.md", "APPEND_SYSTEM.md"] {
                let value = if project {
                    let path = Path::new(".harn").join(name);
                    snap.and_then(|s| s.contents.get(&path))
                        .map(|b| markdown(&path, b).map(str::to_owned))
                        .transpose()?
                } else if let Some(dir) = &native_dir {
                    optional(open(dir, name.as_ref(), false))?
                        .map(|f| read(f, &native.join(name)))
                        .transpose()?
                } else {
                    None
                };
                if let Some(text) = value {
                    if name == "SYSTEM.md" {
                        base = Some(text);
                    } else {
                        append.push(text);
                    }
                }
            }
        }
        this.system = base;
        for part in append {
            this.append.push_str("\n\n");
            this.append.push_str(&part);
        }
        if claude {
            let home = home_dir()?;
            if let Some(dir) = optional(open(&File::open(&home)?, ".claude".as_ref(), true))? {
                this.user_commands(&dir, &home.join(".claude"))?;
            }
        }
        if let Some(dir) = native_dir {
            this.user_commands(&dir, &native)?;
        }
        if let Some(s) = snap {
            for prefix in [".claude/commands", ".harn/commands"] {
                if !claude && prefix.starts_with(".claude") {
                    continue;
                }
                for (path, data) in &s.contents {
                    if let Ok(rel) = path.strip_prefix(prefix) {
                        this.insert(rel, s.root.join(path), markdown(path, data)?)?;
                    }
                }
            }
        }
        Ok(this)
    }

    fn user_commands(&mut self, dir: &File, root: &Path) -> io::Result<()> {
        let mode = optional(
            nix::sys::stat::fstatat(dir, "commands", nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
                .map_err(io::Error::from),
        )?;
        if mode.is_some_and(|s| (s.st_mode & nix::libc::S_IFMT) == nix::libc::S_IFLNK) {
            return Ok(());
        }
        if let Some(commands) = optional(open(dir, "commands".as_ref(), true))? {
            let root = root.join("commands");
            let mut files = BTreeMap::new();
            Self::visit(
                commands,
                &root,
                Path::new(""),
                &mut files,
                MAX_COMMANDS - self.count,
            )?;
            for (rel, text) in files {
                self.insert(&rel, root.join(&rel), &text)?;
            }
        }
        Ok(())
    }

    fn visit(
        dir: File,
        root: &Path,
        prefix: &Path,
        files: &mut BTreeMap<PathBuf, String>,
        limit: usize,
    ) -> io::Result<()> {
        if prefix.components().count() > 64 {
            return Err(io::Error::other("command tree too deep"));
        }
        let mut entries = Dir::from_fd(dir.try_clone()?.into())?;
        for entry in entries.iter() {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            let rel = prefix.join(name);
            let mode =
                nix::sys::stat::fstatat(&dir, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)?
                    .st_mode;
            let kind =
                nix::sys::stat::SFlag::from_bits_truncate(mode) & nix::sys::stat::SFlag::S_IFMT;
            if kind == nix::sys::stat::SFlag::S_IFDIR {
                Self::visit(open(&dir, name, true)?, root, &rel, files, limit)?;
            } else if kind == nix::sys::stat::SFlag::S_IFREG
                && rel.extension() == Some("md".as_ref())
            {
                if files.len() == limit {
                    return Err(io::Error::other("more than 1024 command files"));
                }
                let text = read(open(&dir, name, false)?, &root.join(&rel))?;
                files.insert(rel, text);
            }
        }
        Ok(())
    }

    fn insert(&mut self, rel: &Path, path: PathBuf, text: &str) -> io::Result<()> {
        self.count += 1;
        if self.count > MAX_COMMANDS {
            return Err(io::Error::other("more than 1024 command files"));
        }
        let stem = rel.with_extension("");
        let Some(stem) = stem.to_str().filter(|s| {
            !s.is_empty() && !s.contains(char::is_whitespace) && !s.contains(char::is_control)
        }) else {
            self.notes
                .push(format!("{path:?} [unsupported command name]"));
            return Ok(());
        };
        let name = format!("/{}", stem.replace('/', ":"));
        if is_builtin(&name) {
            self.notes
                .push(format!("{name}: {} shadowed by built-in", path.display()));
        } else if let Some(old) = self
            .commands
            .insert(name.clone(), Command::parse(path, text))
        {
            self.notes.push(format!(
                "{name}: {} shadowed by {}",
                old.path.display(),
                self.commands[&name].path.display()
            ));
        }
        Ok(())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.commands.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.commands.keys().map(String::as_str)
    }

    /// Names with their one-line descriptions.
    pub fn descriptions(&self) -> impl Iterator<Item = (&str, &str)> {
        let entries = self.commands.iter();
        entries.map(|(name, c)| (name.as_str(), c.description.as_str()))
    }

    pub fn help(&self) -> Vec<String> {
        let mut lines = vec![];
        for (name, c) in &self.commands {
            let mut line = format!("{name} {}  {}", c.hint, c.description);
            if let Err(reason) = &c.body {
                line.push_str(&format!(" [unsupported: {reason}]"));
            }
            lines.push(line);
        }
        lines.extend(self.notes.iter().cloned());
        lines
    }

    pub(crate) fn expand(&self, text: &str) -> Result<Option<String>, String> {
        let (name, tail) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let Some(command) = self.commands.get(name) else {
            return Ok(None);
        };
        let body = command
            .body
            .as_ref()
            .map_err(|e| format!("{name} unsupported: {e}"))?;
        substitute(body, tail.trim_start()).map(Some)
    }
}

fn placeholder(s: &str) -> Option<(&str, Option<&str>)> {
    if let Some(tail) = s.strip_prefix("$ARGUMENTS") {
        if let Some(index) = tail
            .strip_prefix('[')
            .and_then(|s| s.split_once(']'))
            .map(|(i, _)| i)
            && !index.is_empty()
            && index.bytes().all(|c| c.is_ascii_digit())
        {
            return Some((&s[.."$ARGUMENTS[]".len() + index.len()], Some(index)));
        }
        return Some(("$ARGUMENTS", None));
    }
    let tail = s.strip_prefix('$')?;
    let len = tail.bytes().take_while(u8::is_ascii_digit).count();
    (len > 0).then(|| (&s[..1 + len], Some(&tail[..len])))
}

fn substitute(mut body: &str, tail: &str) -> Result<String, String> {
    // Only a numbered argument needs the text to split into words.
    let mut args: Option<Vec<String>> = None;
    let mut out = String::new();
    let mut consumed = false;
    while let Some(at) = body.find(['$', '\\']) {
        out.push_str(&body[..at]);
        body = &body[at..];
        let escaped = body.starts_with('\\');
        let candidate = if escaped { &body[1..] } else { body };
        if let Some((token, index)) = placeholder(candidate) {
            let value = match index {
                None => Some(tail),
                Some(_) if escaped => None,
                Some(i) => {
                    if args.is_none() {
                        args = Some(crate::words::words(tail, false)?.pop().unwrap().argv);
                    }
                    i.parse::<usize>()
                        .ok()
                        .and_then(|i| args.as_ref()?.get(i))
                        .map(String::as_str)
                }
            };
            consumed |= !escaped && value.is_some();
            out.push_str(if escaped {
                token
            } else {
                value.unwrap_or(token)
            });
            body = &candidate[token.len()..];
        } else {
            out.push(body.as_bytes()[0] as char);
            body = &body[1..];
        }
    }
    out.push_str(body);
    if !tail.is_empty() && !consumed {
        out.push_str(&format!("\n\nARGUMENTS: {tail}"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_once_using_zero_based_words_and_raw_tail() {
        let tail = r#""query parser" main '$0' "#;
        assert_eq!(
            substitute("$0 at $ARGUMENTS[1]: $2; $12; $ARGUMENTS", tail).unwrap(),
            format!("query parser at main: $0; $12; {tail}")
        );
        assert_eq!(
            substitute(r"\$0 \$ARGUMENTS[0]", "test").unwrap(),
            "$0 $ARGUMENTS[0]\n\nARGUMENTS: test"
        );
        assert_eq!(substitute("$1", "x").unwrap(), "$1\n\nARGUMENTS: x");
        assert_eq!(substitute("$0,$1", r#"'' a\ b"#).unwrap(), ",a b");
        assert!(substitute("$0", "'incomplete").is_err());
    }

    #[test]
    fn the_raw_tail_may_hold_an_apostrophe() {
        let tail = "corrige l'erreur";
        assert_eq!(
            substitute("Fix: $ARGUMENTS", tail).unwrap(),
            "Fix: corrige l'erreur"
        );
        assert_eq!(
            substitute("Review.", tail).unwrap(),
            "Review.\n\nARGUMENTS: corrige l'erreur"
        );
    }

    #[test]
    fn unsupported_markdown_is_never_expanded() {
        for text in [
            "---\nallowed-tools: Bash\n---\nhello",
            "---\nmodel: fast\n---\nhello",
            "before !`echo text` after",
            "  ! run this",
            "---\ndescription: >\n  multiline\n---\nx",
            "---\nargument-hint: \"unclosed\n---\ntext",
        ] {
            let mut custom = Customization::default();
            custom
                .insert(Path::new("demo.md"), "demo.md".into(), text)
                .unwrap();
            assert!(custom.help()[0].contains("unsupported"));
            assert!(custom.expand("/demo").is_err());
        }
    }
}
