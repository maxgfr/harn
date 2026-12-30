use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs, io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// Create an owner-only application directory, including any missing ancestors.
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

pub(crate) fn private_file(file: &fs::File) -> io::Result<()> {
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

pub(crate) fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut io::BufWriter<&fs::File>) -> io::Result<()>,
) -> io::Result<()> {
    use io::Write;
    let parent = path.parent().unwrap_or(Path::new("."));
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    private_file(tmp.as_file())?;
    {
        let mut out = io::BufWriter::new(tmp.as_file());
        write(&mut out)?;
        out.flush()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    fs::File::open(parent)?.sync_all()
}

#[derive(Debug)]
pub(crate) struct LockedFile(pub(crate) fs::File);

impl Drop for LockedFile {
    fn drop(&mut self) {
        // A concurrent fork can briefly inherit the open file description.
        // Release the lease here even if that child has not reached exec yet.
        let _ = self.0.unlock();
    }
}

pub(crate) fn locked(path: &Path, write: bool) -> io::Result<LockedFile> {
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)?;
    if write {
        f.lock()?;
    } else {
        f.lock_shared()?;
    }
    Ok(LockedFile(f))
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: Option<String>,
    /// Terminal display: `clear` (default) or `verbose`.
    pub display: Option<String>,
    pub history: Option<bool>,
    pub pricing: crate::pricing::PricingConfig,
    pub max_cost_usd: Option<f64>,
    pub permissions: crate::permissions::Permissions,
    pub hooks: crate::hooks::HookConfig,
    pub hooks_import: Vec<crate::hooks::Import>,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub aliases: BTreeMap<String, String>,
    pub default_model: Option<String>,
    pub reasoning: Option<String>,
    pub max_tokens: Option<std::num::NonZeroU32>,
    pub sandbox: Option<String>,
    pub network: Option<bool>,
    pub claude_code: ClaudeCodeConfig,
    pub anthropic: AnthropicConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub api: String,
    pub base_url: String,
    pub api_key_env: Option<String>,
}

pub fn home_dir() -> io::Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| io::Error::other("HOME must be an absolute existing directory"))
}

pub fn harn_home() -> io::Result<PathBuf> {
    match env::var_os("HARN_HOME").map(PathBuf::from) {
        Some(p) if p.is_absolute() => Ok(p),
        Some(_) => Err(io::Error::other("HARN_HOME must be absolute")),
        None => Ok(home_dir()?.join(".harn")),
    }
}

impl Config {
    pub fn history_enabled(&self) -> bool {
        self.history != Some(false) && env::var_os("HARN_HISTORY").as_deref() != Some("0".as_ref())
    }

    pub fn resolve_model(
        &self,
        name: &str,
    ) -> Result<crate::provider::ModelRef, crate::provider::ProviderError> {
        self.aliases
            .get(name)
            .map(String::as_str)
            .unwrap_or(name)
            .parse()
    }

    pub fn default_model_name(&self) -> String {
        env::var("HARN_MODEL")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| self.default_model.clone())
            .unwrap_or_else(|| crate::DEFAULT_MODEL.into())
    }

    pub fn resolve_reasoning(
        &self,
        cli: Option<&str>,
    ) -> Result<Option<String>, crate::provider::ProviderError> {
        cli.map(str::to_owned)
            .or_else(|| {
                env::var("HARN_REASONING")
                    .ok()
                    .filter(|level| !level.is_empty())
            })
            .or_else(|| self.reasoning.clone())
            .map(|level| {
                validate_reasoning(&level)?;
                Ok(level)
            })
            .transpose()
    }

    pub fn load() -> io::Result<Self> {
        match crate::hooks::read_config(&harn_home()?.join("config.json")) {
            Ok(bytes) => Self::parse(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let config: Self = serde_json::from_slice(bytes).map_err(io::Error::other)?;
        if config
            .max_cost_usd
            .is_some_and(|n| !n.is_finite() || n < 0.0)
            || config.pricing.models.values().any(|r| !r.valid())
        {
            return Err(io::Error::other(
                "prices and max_cost_usd must be finite and nonnegative",
            ));
        }
        Ok(config)
    }

    /// Set (or with `None` remove) a dotted key in `config.json`, keeping the file valid.
    /// A value that parses as JSON is stored as JSON, anything else as a string.
    pub fn edit(key: &str, value: Option<&str>) -> io::Result<PathBuf> {
        let home = harn_home()?;
        let path = home.join("config.json");
        // Another harn may save a setting at the same time.
        private_dir(&home)?;
        let _lock = locked(&home.join("config.lock"), true)?;
        let mut doc: serde_json::Value = match crate::hooks::read_config(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => return Err(e),
        };
        let (parents, last) = key
            .rsplit_once('.')
            .map_or((None, key), |(p, l)| (Some(p), l));
        let mut node = &mut doc;
        for part in parents.into_iter().flat_map(|p| p.split('.')) {
            if !node.is_object() {
                return Err(io::Error::other(format!("{key} is not inside an object")));
            }
            node = node
                .as_object_mut()
                .unwrap()
                .entry(part)
                .or_insert_with(|| serde_json::json!({}));
        }
        let object = node
            .as_object_mut()
            .ok_or_else(|| io::Error::other(format!("{key} is not inside an object")))?;
        match value {
            Some(v) => {
                let v = serde_json::from_str(v).unwrap_or_else(|_| v.into());
                object.insert(last.into(), v);
            }
            None => {
                object.remove(last);
            }
        }
        let bytes = serde_json::to_vec_pretty(&doc)?;
        let config =
            Self::parse(&bytes).map_err(|e| io::Error::other(format!("invalid {key}: {e}")))?;
        if let Some(level) = &config.reasoning {
            validate_reasoning(level).map_err(|e| io::Error::other(e.to_string()))?;
        }
        if config
            .mode
            .as_deref()
            .is_some_and(|m| !matches!(m, "freehand" | "tools" | "default"))
        {
            return Err(io::Error::other("mode must be freehand or tools"));
        }
        if config
            .display
            .as_deref()
            .is_some_and(|d| !matches!(d, "clear" | "verbose"))
        {
            return Err(io::Error::other("display must be clear or verbose"));
        }
        // Checked only when this edit touches them: an older bad value elsewhere must not
        // block the edit that has nothing to do with it.
        let mut parts = key.split('.');
        let (section, name) = (parts.next(), parts.next());
        let edited = |entry: &str| name.is_none_or(|name| name == entry);
        let problem = match section {
            Some("sandbox") => config
                .sandbox
                .as_deref()
                .filter(|s| !matches!(*s, "off" | "workspace" | "best-effort"))
                .map(|_| "sandbox must be off, workspace or best-effort".to_string()),
            Some("aliases") => config.aliases.iter().find_map(|(name, model)| {
                if !edited(name) {
                    return None;
                }
                let error = model.parse::<crate::provider::ModelRef>().err()?;
                Some(format!("alias {name}: {error}"))
            }),
            Some("providers") => config.providers.iter().find_map(|(name, p)| {
                let known = ["anthropic", "openai-chat", "openai-responses"];
                (edited(name) && !known.contains(&p.api.as_str()))
                    .then(|| format!("provider {name}: api must be one of: {}", known.join(", ")))
            }),
            _ => None,
        };
        if let Some(problem) = problem {
            return Err(io::Error::other(problem));
        }
        atomic_write(&path, |w| {
            use io::Write;
            w.write_all(&bytes)?;
            w.write_all(b"\n")
        })?;
        Ok(path)
    }
}

/// Built-in Anthropic-compatible providers: name, base URL, key variable and
/// the model the model picker suggests.
pub const PRESETS: &[(&str, &str, &str, &str)] = &[
    (
        "zai",
        "https://api.z.ai/api/anthropic",
        "ZAI_API_KEY",
        "glm-5.4",
    ),
    (
        "deepseek",
        "https://api.deepseek.com/anthropic",
        "DEEPSEEK_API_KEY",
        "deepseek-v4-pro",
    ),
    (
        "kimi",
        "https://api.moonshot.ai/anthropic",
        "MOONSHOT_API_KEY",
        "kimi-k3.1-pro",
    ),
    (
        "qwen",
        "https://dashscope-intl.aliyuncs.com/apps/anthropic",
        "DASHSCOPE_API_KEY",
        "qwen4-max",
    ),
    (
        "minimax",
        "https://api.minimax.io/anthropic",
        "MINIMAX_API_KEY",
        "MiniMax-M4",
    ),
];

/// API keys saved with `harn key set`, by provider name, from `keys.json` (mode 0600).
pub fn stored_keys() -> io::Result<BTreeMap<String, String>> {
    match crate::hooks::read_config(&harn_home()?.join("keys.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e),
    }
}

/// Save (or with `None` remove) the API key of a provider.
pub fn store_key(provider: &str, key: Option<&str>) -> io::Result<PathBuf> {
    if provider.is_empty()
        || !provider
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(io::Error::other("invalid provider name"));
    }
    let home = harn_home()?;
    private_dir(&home)?;
    let _lock = locked(&home.join("keys.lock"), true)?;
    let mut keys = stored_keys()?;
    match key {
        Some(key) => keys.insert(provider.into(), key.into()),
        None => keys.remove(provider),
    };
    let path = home.join("keys.json");
    atomic_write(&path, |w| {
        serde_json::to_writer_pretty(w, &keys).map_err(io::Error::other)
    })?;
    Ok(path)
}

pub fn validate_reasoning(level: &str) -> Result<(), crate::provider::ProviderError> {
    match level {
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => Ok(()),
        _ => Err(crate::provider::ProviderError::new(
            "reasoning must be one of: none, minimal, low, medium, high, xhigh, max",
        )),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClaudeCodeConfig {
    pub permission_mode: String,
    pub args: Vec<String>,
}

impl Default for ClaudeCodeConfig {
    fn default() -> Self {
        Self {
            permission_mode: "acceptEdits".into(),
            args: Vec::new(),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnthropicConfig {
    pub cache_ttl: CacheTtl,
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheTtl {
    #[default]
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}
