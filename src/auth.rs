mod login;
mod transport;

use crate::{
    config::{harn_home, private_dir, private_file},
    provider::ProviderError,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use transport::{get, post, token_endpoint};

pub use login::login;
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
pub const RESOURCE: &str = "https://api.openai.com/v1";
pub const USAGE_URL: &str = "https://chatgpt.com/settings/usage";
type Result<T> = std::result::Result<T, ProviderError>;

fn error(msg: impl Into<String>) -> ProviderError {
    ProviderError::new(msg)
}
fn disk(_: io::Error) -> ProviderError {
    error("could not access harn credential storage")
}
fn need_login() -> ProviderError {
    error("ChatGPT sign-in required; run harn login chatgpt")
}
fn plan_disabled() -> ProviderError {
    error(format!(
        "ChatGPT plan usage is not enabled; see {USAGE_URL} or use an API key"
    ))
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| error("secure randomness unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Default, Serialize, Deserialize)]
struct AuthFile {
    chatgpt: Accounts,
}

#[derive(Default, Serialize, Deserialize)]
struct Accounts {
    accounts: Vec<Account>,
    active: Option<usize>,
}

// Intentionally no Debug implementation: this record contains credentials.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Account {
    label: String,
    email: String,
    sub: String,
    client_id: String,
    access_token: String,
    refresh_token: String,
    id_token: String,
    scopes: Vec<String>,
    expires_at: u64,
}

impl Account {
    fn clear(&mut self) {
        self.access_token.clear();
        self.refresh_token.clear();
        self.id_token.clear();
        self.expires_at = 0;
    }

    fn apply(&mut self, token: &Value, initial: bool) -> Result<()> {
        let required = |key: &str| {
            token[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| error(format!("token response missing {key}")))
        };
        let access = required("access_token")?;
        let refresh = required("refresh_token")?;
        let expiry = token["expires_in"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(|| error("invalid token expiry"))?;
        if initial || token.get("scope").is_some() {
            self.scopes = token["scope"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .map(str::to_owned)
                .collect();
        }
        self.access_token = access.into();
        self.refresh_token = refresh.into();
        self.expires_at = now().saturating_add(expiry);
        if let Some(id) = token["id_token"].as_str().filter(|s| !s.is_empty()) {
            self.id_token = id.into();
        }
        Ok(())
    }

    fn check_plan(&self) -> Result<()> {
        if self.scopes.iter().any(|s| s == PLAN_SCOPE) {
            Ok(())
        } else {
            Err(plan_disabled())
        }
    }
}

impl Accounts {
    fn select(&self, selector: Option<&str>) -> Result<usize> {
        if let Some(selector) = selector {
            if let Some(i) = self
                .accounts
                .iter()
                .position(|a| a.label == selector && a.email != selector)
            {
                return Ok(i);
            }
            let mut matches = self
                .accounts
                .iter()
                .enumerate()
                .filter(|(_, a)| a.email == selector || a.label == selector);
            let i = matches
                .next()
                .map(|(i, _)| i)
                .ok_or_else(|| error("unknown ChatGPT account"))?;
            if matches.next().is_some() {
                return Err(error(
                    "ambiguous ChatGPT email; use the account label shown by login",
                ));
            }
            Ok(i)
        } else {
            self.active
                .filter(|i| *i < self.accounts.len())
                .ok_or_else(need_login)
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", random()?));
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        private_file(&f)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(disk)
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Default for Store {
    fn default() -> Self {
        Self::new(harn_home())
    }
}

/// Local sign-in metadata only; inspecting it does not refresh or expose credentials.
pub struct SignInStatus {
    pub signed_in: bool,
    pub expires_at: u64,
    pub plan_scope: bool,
}

impl Store {
    pub fn sign_in_status(&self, selector: Option<&str>) -> Result<Option<SignInStatus>> {
        let accounts = self.load()?;
        if selector.is_none() && accounts.active.is_none() {
            return Ok(None);
        }
        let account = &accounts.accounts[accounts.select(selector)?];
        Ok(Some(SignInStatus {
            signed_in: !account.refresh_token.is_empty(),
            expires_at: account.expires_at,
            plan_scope: account.check_plan().is_ok(),
        }))
    }

    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn load(&self) -> Result<Accounts> {
        match File::open(self.root.join("auth.json")) {
            Ok(mut file) => {
                private_dir(&self.root).map_err(disk)?;
                private_file(&file).map_err(disk)?;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).map_err(disk)?;
                serde_json::from_slice::<AuthFile>(&bytes)
                    .map(|a| a.chatgpt)
                    .map_err(|_| error("invalid auth.json"))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Accounts::default()),
            Err(e) => Err(disk(e)),
        }
    }

    fn save(&self, accounts: Accounts) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&AuthFile { chatgpt: accounts })
            .map_err(|_| error("could not encode credentials"))?;
        atomic_write(&self.root.join("auth.json"), &bytes)
    }

    fn lock(&self) -> Result<File> {
        private_dir(&self.root).map_err(disk)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(self.root.join("auth.lock"))
            .map_err(disk)?;
        private_file(&file).map_err(disk)?;
        file.lock().map_err(disk)?;
        Ok(file)
    }

    fn host_id(&self) -> Result<String> {
        let _lock = self.lock()?;
        let path = self.root.join("host_id");
        match fs::read_to_string(&path) {
            Ok(s) => return Ok(s.trim().into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(disk(e)),
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| error("secure randomness unavailable"))?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let id = format!(
            "urn:uuid:{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        atomic_write(&path, id.as_bytes())?;
        Ok(id)
    }

    pub fn session(&self, selector: Option<&str>) -> Result<ChatGptSession> {
        let data = self.load()?;
        let account = &data.accounts[data.select(selector)?];
        Ok(ChatGptSession {
            store: self.clone(),
            client_id: account.client_id.clone(),
            sub: account.sub.clone(),
        })
    }

    pub fn logout(&self, selector: Option<&str>) -> Result<()> {
        let _lock = self.lock()?;
        let mut data = self.load()?;
        let index = data.select(selector)?;
        let account = &mut data.accounts[index];
        if !account.refresh_token.is_empty() && !transport::revoke(account) {
            eprintln!(
                "Remote revocation not confirmed; disconnect harn in ChatGPT settings if needed."
            );
        }
        account.clear();
        self.save(data)
    }
}

pub struct ChatGptSession {
    store: Store,
    client_id: String,
    sub: String,
}

impl ChatGptSession {
    fn index(&self, data: &Accounts) -> Result<usize> {
        data.accounts
            .iter()
            .position(|a| a.client_id == self.client_id && a.sub == self.sub)
            .ok_or_else(need_login)
    }

    // Passing the rejected access token forces a refresh unless another process already replaced it.
    pub fn access_token(&self, rejected: Option<&str>) -> Result<String> {
        let _lock = self.store.lock()?;
        let mut data = self.store.load()?;
        let i = self.index(&data)?;
        let account = &mut data.accounts[i];
        if account.refresh_token.is_empty() && account.id_token.is_empty() {
            return Err(need_login());
        }
        account.check_plan()?;
        if account.refresh_token.is_empty() {
            return Err(need_login());
        }
        if !account.access_token.is_empty()
            && account.expires_at > now().saturating_add(300)
            && rejected != Some(account.access_token.as_str())
        {
            return Ok(account.access_token.clone());
        }
        match post(
            &token_endpoint(),
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &account.client_id),
                ("refresh_token", &account.refresh_token),
                ("resource", RESOURCE),
            ],
        ) {
            Ok(token) => account.apply(&token, false)?,
            Err(e) if e.terminal => {
                account.clear();
                self.store.save(data)?;
                return Err(need_login());
            }
            Err(e) => return Err(e.into_provider("ChatGPT refresh failed")),
        }
        let result = account.check_plan().map(|()| account.access_token.clone());
        self.store.save(data)?;
        result
    }

    pub fn models(&self, base: &str) -> Result<Vec<(String, String)>> {
        let url = format!("{}/models", base.trim_end_matches('/'));
        let token = self.access_token(None)?;
        let reply = match get(&url, Some(&token)) {
            Err(e) if e.status == Some(401) => get(&url, Some(&self.access_token(Some(&token))?)),
            other => other,
        }
        .map_err(|e| e.into_provider("ChatGPT model listing failed"))?;
        let models = reply["models"]
            .as_array()
            .ok_or_else(|| error("invalid ChatGPT model catalog"))?;
        Ok(models
            .iter()
            .filter(|m| m["visibility"] == "list")
            .filter_map(|m| {
                Some((
                    m["slug"].as_str()?.into(),
                    m["display_name"].as_str()?.into(),
                ))
            })
            .collect())
    }
}

pub fn api_base() -> String {
    std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| RESOURCE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn private_atomic_storage_and_host_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into());
        let host = store.host_id().unwrap();
        assert_eq!(host.len(), "urn:uuid:".len() + 36);
        assert_eq!(&host[23..24], "4");
        assert_eq!(store.host_id().unwrap(), host);
        let _lock = store.lock().unwrap();
        store
            .save(Accounts {
                active: Some(0),
                accounts: vec![Account {
                    email: "test@example.test".into(),
                    label: "test".into(),
                    client_id: "issued".into(),
                    sub: "subject".into(),
                    access_token: "fake-access".into(),
                    refresh_token: "fake-refresh".into(),
                    id_token: "fake-id".into(),
                    scopes: vec![PLAN_SCOPE.into()],
                    expires_at: 123,
                }],
            })
            .unwrap();
        let path = dir.path().join("auth.json");
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(
            dir.path().join("auth.json"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let data = store.load().unwrap();
        assert_eq!(
            fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(dir.path().join("auth.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(data.active, Some(0));
        assert!(data.accounts[0].access_token == "fake-access");
        assert!(data.accounts[0].refresh_token == "fake-refresh");
        assert_eq!(data.select(Some("test@example.test")).unwrap(), 0);
    }
}
