use super::trust::{self, Fingerprint, Snapshot};
use crate::config::{Config, harn_home, home_dir};
use regex_lite::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub type HookConfig = BTreeMap<String, Value>;

/// A native matcher group for programmatic hook registration.
#[derive(Debug, Clone, Serialize)]
pub struct HookGroup {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    pub hooks: Vec<HookHandler>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFailure {
    Block,
    Continue,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum HookHandler {
    Command {
        command: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        timeout: Option<u64>,
        #[serde(rename = "onFailure", skip_serializing_if = "Option::is_none")]
        on_failure: Option<OnFailure>,
        #[serde(rename = "statusMessage", skip_serializing_if = "Option::is_none")]
        status_message: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Import {
    Claude,
    Codex,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Native,
    Claude,
    Codex,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Event {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    Stop,
    PreCompact,
    Notification,
    SessionEnd,
}
impl Event {
    pub(super) fn gate(self) -> bool {
        matches!(
            self,
            Self::UserPromptSubmit | Self::PreToolUse | Self::PostToolUse
        )
    }
    pub(super) fn subject(self) -> Option<&'static str> {
        match self {
            Self::SessionStart => Some("source"),
            Self::PreToolUse | Self::PostToolUse => Some("tool_name"),
            Self::PreCompact => Some("trigger"),
            Self::SessionEnd => Some("reason"),
            Self::Notification => Some("notification_type"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum Matcher {
    All,
    Names(Vec<String>),
    Pattern(Regex),
}
impl Matcher {
    fn new(s: &str, dialect: Dialect) -> Result<Self, String> {
        if s.len() > 4096 {
            return Err("matcher exceeds 4 KiB".into());
        }
        if s.is_empty() || s == "*" {
            return Ok(Self::All);
        }
        if s.bytes().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, b'_' | b'|')
                || (dialect != Dialect::Codex && b", -".contains(&c))
        }) {
            let mut names: Vec<_> = s.split(['|', ',']).map(|s| s.trim().to_owned()).collect();
            names.sort();
            names.dedup();
            return Ok(Self::Names(names));
        }
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\\'
                && chars
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() && !"dDsSwWbnrtf".contains(c))
            {
                return Err("unsupported matcher escape".into());
            }
        }
        RegexBuilder::new(s)
            .size_limit(1 << 20)
            .build()
            .map(Self::Pattern)
            .map_err(|e| format!("invalid matcher: {e}"))
    }
    fn equivalent(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::All, Self::All) => true,
            (Self::Names(a), Self::Names(b)) => a == b,
            (Self::Pattern(a), Self::Pattern(b)) => a.as_str() == b.as_str(),
            _ => false,
        }
    }
    fn matches(&self, s: &str) -> bool {
        match self {
            Self::All => true,
            Self::Names(v) => v.iter().any(|n| n == s),
            Self::Pattern(r) => r.is_match(s),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Handler {
    pub event: Event,
    pub dialect: Dialect,
    pub file: PathBuf,
    pub group: usize,
    pub index: usize,
    pub project: bool,
    pub matcher: String,
    pub command: String,
    pub timeout: u64,
    pub status_message: Option<String>,
    pub(super) block_failure: Option<bool>,
    compiled: Matcher,
}
impl Handler {
    pub(super) fn matches(&self, s: &str) -> bool {
        self.compiled.matches(s)
    }
}

#[derive(Default, Debug)]
pub struct Hooks {
    pub(crate) rules: crate::permissions::Rules,
    pub customization: crate::customization::Customization,
    pub(super) handlers: Vec<Handler>,
    pub diagnostics: Vec<String>,
    pub errors: Vec<String>,
    pub root: PathBuf,
    pub trust_state: &'static str,
    fingerprint: Option<Fingerprint>,
    pub(super) credential_vars: Vec<String>,
}
#[derive(Deserialize, Default)]
struct Settings {
    #[serde(default)]
    hooks: HookConfig,
    #[serde(rename = "disableAllHooks", default)]
    disabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexFile {
    #[serde(default)]
    hooks: HookConfig,
    #[serde(rename = "description")]
    _description: Option<String>,
}

pub(super) fn codex_home() -> io::Result<PathBuf> {
    match std::env::var_os("CODEX_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => Ok(p),
        Some(_) => Err(io::Error::other("CODEX_HOME must be absolute")),
        None => Ok(home_dir()?.join(".codex")),
    }
}

struct Source {
    path: PathBuf,
    dialect: Dialect,
    project: bool,
    settings: Settings,
}

impl Hooks {
    pub fn handlers(&self) -> &[Handler] {
        &self.handlers
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(self.errors.join("\n")))
        }
    }
    /// Compile typed native registrations in the supplied order.
    pub fn from_groups(
        root: &Path,
        groups: impl IntoIterator<Item = (Event, HookGroup)>,
    ) -> io::Result<Self> {
        let mut map = BTreeMap::<String, Vec<HookGroup>>::new();
        for (event, group) in groups {
            map.entry(format!("{event:?}")).or_default().push(group);
        }
        let map = map
            .into_iter()
            .map(|(event, groups)| Ok((event, serde_json::to_value(groups)?)))
            .collect::<io::Result<_>>()?;
        Self::from_config(root, &map)
    }
    pub fn from_config(root: &Path, hooks: &HookConfig) -> io::Result<Self> {
        let mut this = Self {
            root: root.canonicalize()?,
            trust_state: "programmatic",
            ..Self::default()
        };
        this.add_source(Path::new("<library>"), Dialect::Native, false, hooks);
        this.validate()?;
        Ok(this)
    }
    /// Discover user sources and the currently trusted project snapshot.
    pub fn discover(cwd: &Path, config: &Config) -> io::Result<Self> {
        let root = trust::project_root(cwd)?;
        Self::at_root(&root, config)
    }
    /// Recheck a root already resolved at session launch.
    pub fn at_root(root: &Path, config: &Config) -> io::Result<Self> {
        if let Some(expected) = trust::grants()?.get(root) {
            let snap = Snapshot::read(root)
                .map_err(|e| io::Error::other(format!("project_trust_changed: {e}")))?;
            if &snap.fingerprint != expected {
                return Err(io::Error::other("project_trust_changed"));
            }
            Self::load(root, config, Some(&snap))
        } else {
            Self::load(root, config, None)
        }
    }
    /// Build the exact set shown during trust review without executing commands.
    pub fn load(root: &Path, config: &Config, snapshot: Option<&Snapshot>) -> io::Result<Self> {
        let mut this = Self {
            customization: crate::customization::Customization::load(
                snapshot,
                config.hooks_import.contains(&Import::Claude),
            )?,
            root: root.into(),
            fingerprint: snapshot.map(|s| s.fingerprint.clone()),
            trust_state: if snapshot.is_some() {
                "trusted"
            } else if trust::has_customizations(root) {
                "untrusted"
            } else {
                "no project customizations"
            },
            credential_vars: config
                .providers
                .values()
                .filter_map(|p| p.api_key_env.clone())
                .collect(),
            ..Self::default()
        };
        let mut sources = vec![];
        let native = harn_home()?.join("config.json");
        this.rules
            .add(&config.permissions, native.parent().unwrap(), &native)?;
        this.add_source(&native, Dialect::Native, false, &config.hooks);
        let mut imports = Vec::new();
        for import in &config.hooks_import {
            if !imports.contains(import) {
                imports.push(*import);
            }
        }
        for project in [false, true] {
            if project && snapshot.is_none() {
                break;
            }
            if project {
                let name = Path::new(".harn/config.json");
                if let Some(bytes) = snapshot.and_then(|s| s.contents.get(name)) {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Project {
                        #[serde(default)]
                        permissions: crate::permissions::Permissions,
                        #[serde(default)]
                        hooks: HookConfig,
                    }
                    let file = root.join(name);
                    let settings: Project = serde_json::from_slice(bytes)
                        .map_err(|e| io::Error::other(format!("{}: {e}", file.display())))?;
                    this.rules.add(&settings.permissions, root, &file)?;
                    sources.push(Source {
                        path: file,
                        dialect: Dialect::Native,
                        project,
                        settings: Settings {
                            hooks: settings.hooks,
                            disabled: false,
                        },
                    });
                }
            }
            for import in &imports {
                let (dialect, files) = match (import, project) {
                    (Import::Claude, false) => (
                        Dialect::Claude,
                        vec![home_dir()?.join(".claude/settings.json")],
                    ),
                    (Import::Codex, false) => {
                        (Dialect::Codex, vec![codex_home()?.join("hooks.json")])
                    }
                    (Import::Claude, true) => (
                        Dialect::Claude,
                        vec![
                            root.join(".claude/settings.json"),
                            root.join(".claude/settings.local.json"),
                        ],
                    ),
                    (Import::Codex, true) => (Dialect::Codex, vec![root.join(".codex/hooks.json")]),
                };
                for file in files {
                    let bytes;
                    let data = if project {
                        let Some(value) =
                            snapshot.and_then(|s| s.contents.get(file.strip_prefix(root).unwrap()))
                        else {
                            continue;
                        };
                        value
                    } else {
                        let data = if dialect == Dialect::Claude {
                            super::claude_settings()
                        } else {
                            super::read_config(&file)
                        };
                        bytes = match data {
                            Ok(b) => b,
                            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                            Err(e) => return Err(e),
                        };
                        &bytes
                    };
                    let settings = if dialect == Dialect::Claude {
                        serde_json::from_slice(data)
                    } else {
                        serde_json::from_slice::<CodexFile>(data).map(|s| Settings {
                            hooks: s.hooks,
                            disabled: false,
                        })
                    }
                    .map_err(|e| io::Error::other(format!("{}: {e}", file.display())))?;
                    sources.push(Source {
                        path: file,
                        settings,
                        project,
                        dialect,
                    });
                }
            }
        }
        let disabled = sources
            .iter()
            .any(|s| s.dialect == Dialect::Claude && s.settings.disabled);
        for s in sources {
            if disabled && s.dialect == Dialect::Claude {
                this.diagnostics.push(format!(
                    "{}: Claude import disabled by disableAllHooks",
                    s.path.display()
                ));
                continue;
            }
            let start = this.handlers.len();
            this.add_source(&s.path, s.dialect, s.project, &s.settings.hooks);
            if s.dialect != Dialect::Native {
                let mut counts = BTreeMap::new();
                for h in &this.handlers[start..] {
                    *counts.entry(format!("{:?}", h.event)).or_insert(0) += 1;
                }
                this.diagnostics.push(format!("Imported {:?} {} {counts:?} under harn trust; upstream activation, permissions and sandbox settings are separate",s.dialect,s.path.display()));
            }
        }
        Ok(this)
    }
    /// Rebuild the registration list when the granted project snapshot changes.
    pub fn needs_reload(&self) -> io::Result<bool> {
        if self.root.as_os_str().is_empty() {
            return Ok(true);
        }
        let grant = trust::grants()?.remove(&self.root);
        if grant != self.fingerprint {
            return Ok(true);
        }
        Ok(match grant {
            Some(f) => !Snapshot::read(&self.root).is_ok_and(|s| s.fingerprint == f),
            None => (self.trust_state == "untrusted") != trust::has_customizations(&self.root),
        })
    }
    pub(crate) fn check_trust(&self) -> io::Result<()> {
        if let Some(f) = &self.fingerprint
            && (trust::grants()?.get(&self.root) != Some(f)
                || !trust::Snapshot::read(&self.root).is_ok_and(|s| s.fingerprint == *f))
        {
            return Err(io::Error::other("project_trust_changed"));
        }
        Ok(())
    }
    fn add_source(&mut self, path: &Path, dialect: Dialect, project: bool, map: &HookConfig) {
        for (name, groups) in map {
            let loc = format!("{} {name}", path.display());
            let event: Event = match serde_json::from_value(Value::String(name.clone())) {
                Ok(e) if !(dialect == Dialect::Codex && e == Event::Notification) => e,
                _ => {
                    let n = groups
                        .as_array()
                        .map(|g| {
                            g.iter()
                                .map(|v| v["hooks"].as_array().map_or(0, Vec::len))
                                .sum::<usize>()
                        })
                        .unwrap_or(0);
                    self.problem(
                        dialect == Dialect::Native,
                        format!("{loc}: unsupported event ({n} handlers)"),
                    );
                    continue;
                }
            };
            let strict = dialect == Dialect::Native || event.gate();
            let Some(groups) = groups.as_array() else {
                self.problem(strict, format!("{loc}: expected group array"));
                continue;
            };
            for (group, g) in groups.iter().enumerate() {
                let loc = format!("{loc}[{group}]");
                let Some(obj) = g.as_object() else {
                    self.problem(strict, format!("{loc}: expected group"));
                    continue;
                };
                if let Some(k) = obj
                    .keys()
                    .find(|k| !matches!(k.as_str(), "matcher" | "hooks"))
                {
                    self.problem(strict, format!("{loc}: unsupported group field {k}"));
                    continue;
                }
                let matcher = match g.get("matcher") {
                    None => "",
                    Some(Value::String(s)) => s,
                    _ => {
                        self.problem(strict, format!("{loc}: expected string matcher"));
                        continue;
                    }
                };
                let compiled = match Matcher::new(matcher, dialect) {
                    Ok(m) => m,
                    Err(e) => {
                        self.problem(strict, format!("{loc}: {e}"));
                        continue;
                    }
                };
                let (matcher, compiled) = if event.subject().is_none() {
                    if !matcher.is_empty() {
                        self.diagnostics
                            .push(format!("{loc}: matcher ignored on unfiltered event"));
                    }
                    ("*", Matcher::All)
                } else {
                    (if matcher.is_empty() { "*" } else { matcher }, compiled)
                };
                if dialect == Dialect::Codex
                    && matches!(event, Event::PreToolUse | Event::PostToolUse)
                    && ["Read", "Edit", "Write", "apply_patch"]
                        .iter()
                        .any(|n| matcher.split('|').any(|s| s == *n))
                {
                    self.diagnostics.push(format!(
                        "{loc}: harn projects Bash, read, write and edit; no apply_patch aliases"
                    ));
                }
                if dialect == Dialect::Codex && g.get("hooks").is_none() {
                    continue;
                }
                let Some(list) = g["hooks"].as_array() else {
                    self.problem(strict, format!("{loc}: expected hooks array"));
                    continue;
                };
                for (index, h) in list.iter().enumerate() {
                    let loc = format!("{loc}.hooks[{index}]");
                    if h["type"].as_str().is_some_and(|s| s != "command") {
                        self.problem(
                            dialect == Dialect::Native,
                            format!("{loc}: unsupported handler type {}", h["type"]),
                        );
                        continue;
                    }
                    match command(h) {
                        Ok((cmd, timeout, status_message, block_failure)) => {
                            if self.handlers.iter().any(|old| {
                                old.event == event
                                    && (old.dialect == dialect
                                        || event != Event::UserPromptSubmit
                                            && old.dialect != Dialect::Codex
                                            && dialect != Dialect::Codex)
                                    && old.compiled.equivalent(&compiled)
                                    && old.command == cmd
                                    && old.timeout == timeout
                                    && old.status_message == status_message
                                    && old.block_failure == block_failure
                            }) {
                                self.diagnostics.push(format!("{loc}: duplicate handler"));
                                continue;
                            }
                            self.handlers.push(Handler {
                                event,
                                dialect,
                                file: path.into(),
                                project,
                                group,
                                index,
                                matcher: matcher.into(),
                                compiled: compiled.clone(),
                                command: cmd.into(),
                                timeout,
                                status_message,
                                block_failure,
                            });
                        }
                        Err(e) => self.problem(strict, format!("{loc}: {e}")),
                    }
                }
            }
        }
    }
    fn problem(&mut self, fatal: bool, reason: String) {
        if fatal {
            self.errors.push(reason)
        } else {
            self.diagnostics.push(reason)
        }
    }
}

type CommandFields<'a> = (&'a str, u64, Option<String>, Option<bool>);
fn command(h: &Value) -> Result<CommandFields<'_>, String> {
    let obj = h.as_object().ok_or("expected command handler")?;
    for (k, v) in obj {
        match k.as_str() {
            "type" | "command" | "timeout" | "statusMessage" | "onFailure" | "commandWindows"
            | "command_windows" => {}
            "async" | "asyncRewake" if v == false => {}
            "shell" if v == "sh" || v == "/bin/sh" => {}
            _ => return Err(format!("unsupported command field {k}")),
        }
    }
    if h["type"] != "command" {
        return Err("expected type command".into());
    }
    let cmd = h["command"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .ok_or("expected shell command")?;
    if [
        "CLAUDE_PLUGIN_",
        "CODEX_PLUGIN_",
        "PLUGIN_ROOT",
        "PLUGIN_DATA",
        "CLAUDE_ENV_FILE",
    ]
    .iter()
    .any(|v| cmd.contains(v))
    {
        return Err("unsupported plugin or environment-file dependency".into());
    }
    let timeout = h
        .get("timeout")
        .map_or(Some(60), Value::as_u64)
        .filter(|v| (1..=600).contains(v))
        .ok_or("timeout must be 1..600 seconds")?;
    let status = h
        .get("statusMessage")
        .map(|v| v.as_str().map(str::to_owned).ok_or("invalid statusMessage"))
        .transpose()?;
    let block = match h.get("onFailure") {
        None => None,
        Some(v) if v == "block" => Some(true),
        Some(v) if v == "continue" => Some(false),
        _ => return Err("invalid onFailure".into()),
    };
    Ok((cmd, timeout, status, block))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_names_and_search_regex_follow_the_origin() {
        let matches =
            |p: &str, d: Dialect, subject: &str| Matcher::new(p, d).unwrap().matches(subject);
        assert!(matches("Edit, MultiEdit", Dialect::Claude, "Edit"));
        assert!(!matches("Edit", Dialect::Native, "MultiEdit"));
        assert!(!matches("Edit", Dialect::Codex, "edit"));
        assert!(matches("Edit.*", Dialect::Native, "MultiEdit"));
        assert!(!matches("^Edit.*$", Dialect::Native, "MultiEdit"));
        assert!(matches("^mcp__fs__.*$", Dialect::Native, "mcp__fs__list"));
        assert!(!matches("^mcp__fs__.*$", Dialect::Native, "Read"));
        assert!(matches("*", Dialect::Codex, "read"));
        assert!(Matcher::new(r"(foo)\1", Dialect::Claude).is_err());
    }
}
