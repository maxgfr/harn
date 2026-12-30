use harn::{
    auth::{PLAN_SCOPE, Store},
    config::{Config, PRESETS, harn_home, stored_keys},
    session::timestamp,
};
use std::{
    env,
    fs::{self, OpenOptions},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, UNIX_EPOCH},
};

pub const KEYS: [&str; 3] = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "OPENROUTER_API_KEY"];

fn check(ok: bool, text: &str) {
    let text = harn::terminal::stdout(text);
    println!("{} {text}", if ok { "✓" } else { "✗" });
}

pub fn key_present(name: &str) -> bool {
    env::var(name).is_ok_and(|s| !s.is_empty())
}

/// Built-in key variables by provider name.
pub fn variable(provider: &str) -> Option<&'static str> {
    match provider {
        "anthropic" => Some(KEYS[0]),
        "openai" => Some(KEYS[1]),
        "openrouter" => Some(KEYS[2]),
        name => PRESETS.iter().find(|p| p.0 == name).map(|p| p.2),
    }
}

fn writable() -> bool {
    let Ok(root) = harn_home() else { return false };
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)
        .is_err()
        || fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).is_err()
    {
        return false;
    }
    let mut bytes = [0; 8];
    if getrandom::fill(&mut bytes).is_err() {
        return false;
    }
    let path = root.join(format!(".doctor-{:016x}", u64::from_ne_bytes(bytes)));
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(_) => fs::remove_file(path).is_ok(),
        Err(_) => false,
    }
}

pub(super) fn executable(name: &std::ffi::OsStr) -> bool {
    let path = Path::new(name);
    let ok = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if path.components().count() > 1 || path.is_absolute() {
        ok(path)
    } else {
        env::var_os("PATH")
            .is_some_and(|paths| env::split_paths(&paths).any(|dir| ok(&dir.join(path))))
    }
}

/// The model to use when none is configured: the built-in default with an
/// Anthropic key, else the first route that works on this machine. A key saved
/// with `harn key set` counts like its environment variable.
pub fn default_model(config: &Config) -> String {
    let stored = stored_keys().unwrap_or_default();
    let keyed = |provider: &str| {
        variable(provider).is_some_and(key_present) || stored.contains_key(provider)
    };
    let configured = key_present("HARN_MODEL") || config.default_model.is_some();
    if configured || keyed("anthropic") {
        return config.default_model_name();
    }
    let signed_in = Store::from_env()
        .and_then(|store| store.sign_in_status(None))
        .is_ok_and(|info| info.is_some_and(|i| i.signed_in && i.plan_scope));
    let claude = env::var_os("HARN_CLAUDE_BIN").unwrap_or_else(|| "claude".into());
    if signed_in {
        "chatgpt/gpt-6.2-sol"
    } else if keyed("openai") {
        "openai/gpt-6.2-sol"
    } else if keyed("openrouter") {
        "openrouter/anthropic/claude-sonnet-5-5"
    } else if executable(&claude) {
        "claude-code/sonnet"
    } else if let Some((name, _, _, model)) = PRESETS.iter().find(|p| keyed(p.0)) {
        return format!("{name}/{model}");
    } else {
        return config.default_model_name();
    }
    .into()
}

pub fn run(config: &Config, account: Option<&str>) -> bool {
    check(writable(), "HARN_HOME writable");
    let probe = |network| {
        std::env::current_exe().and_then(|exe| harn::sandbox::Policy::available(network, exe))
    };
    match probe(true) {
        Ok(()) => {
            check(true, "Workspace sandbox available");
            if let Err(e) = probe(false) {
                check(false, &format!("Sandbox network blocking unavailable: {e}"));
            }
        }
        Err(e) => check(false, &format!("Workspace sandbox unavailable: {e}")),
    }
    match config.resolve_model(&default_model(config)) {
        Ok(model) => check(true, &format!("Default model: {model}")),
        Err(_) => check(false, "Default model: invalid"),
    }
    let stored = stored_keys().unwrap_or_else(|e| {
        check(false, &format!("Saved keys: {e}"));
        Default::default()
    });
    let mut usable = false;
    for provider in ["anthropic", "openai", "openrouter"]
        .into_iter()
        .chain(PRESETS.iter().map(|p| p.0))
    {
        let key = variable(provider).expect("built-in provider");
        let (env, saved) = (key_present(key), stored.contains_key(provider));
        // The presets are optional: list one only when it has a key.
        if !env && !saved && !KEYS.contains(&key) {
            continue;
        }
        let state = match (env, saved) {
            (true, _) => "present",
            (_, true) => "not set, key saved",
            _ => "not set",
        };
        check(env || saved, &format!("{key}: {state}"));
        usable |= env || saved;
    }
    match Store::from_env().and_then(|store| store.sign_in_status(account)) {
        Ok(Some(info)) => {
            check(info.signed_in, "ChatGPT sign-in");
            if info.signed_in {
                if info.expires_at != 0 {
                    let expires = UNIX_EPOCH.checked_add(Duration::from_secs(info.expires_at));
                    println!(
                        "– ChatGPT token expiry (UTC): {}",
                        expires.map(timestamp).unwrap_or_else(|| "unknown".into())
                    );
                }
                check(
                    info.plan_scope,
                    &format!("ChatGPT plan scope: {PLAN_SCOPE}"),
                );
                usable |= info.plan_scope;
            }
        }
        Ok(None) => println!("– ChatGPT sign-in: not configured"),
        Err(_) => check(false, "ChatGPT sign-in: could not read selected account"),
    }
    let claude = env::var_os("HARN_CLAUDE_BIN").unwrap_or_else(|| "claude".into());
    if executable(&claude) {
        check(true, "claude binary found");
        match Command::new(&claude)
            .arg("--version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(output) if output.status.success() => {
                let mut version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                for key in KEYS {
                    if let Ok(value) = env::var(key)
                        && !value.is_empty()
                    {
                        version = version.replace(&value, "[redacted]");
                    }
                }
                check(true, &format!("claude --version: {version}"));
                println!("– Claude sign-in is managed by the official CLI (not verified)");
                usable = true;
            }
            _ => check(false, "claude --version failed"),
        }
    } else {
        check(false, "claude binary not found");
    }
    if key_present("ANTHROPIC_API_KEY") {
        println!("– Warning: claude may bill ANTHROPIC_API_KEY instead of your subscription");
    }
    if harn::backend::claude_code::redirected() {
        println!("– Warning: {}", harn::backend::claude_code::REDIRECTED);
    }
    let ollama = config.providers.get("ollama");
    let base = ollama.map_or(harn::provider::ollama::DEFAULT_BASE, |p| &p.base_url);
    let key = ollama
        .and_then(|p| p.api_key_env.as_ref())
        .and_then(|k| env::var(k).ok());
    let inspector = harn::provider::ollama::Inspector::new(base, key.as_deref());
    let models = inspector.loaded_models();
    check(models.is_some(), "Ollama reachable");
    usable |= models.is_some();
    for (model, loaded) in models.unwrap_or_default() {
        let maximum = inspector.maximum(&model);
        let ctx = harn::provider::ollama::Context { loaded, maximum };
        let maximum = maximum.map_or("unknown".into(), |n| n.to_string());
        let advice = if loaded < 32768 && ctx.maximum.is_some_and(|max| max > loaded) {
            ctx.advice(loaded)
        } else {
            String::new()
        };
        println!(
            "– Ollama {}: loaded {loaded} tokens, model maximum {maximum}. {advice}",
            harn::terminal::stdout(&model)
        );
    }
    check(executable("bash".as_ref()), "bash present");
    for (name, provider) in &config.providers {
        let available = matches!(
            provider.api.as_str(),
            "anthropic" | "openai-chat" | "openai-responses"
        ) && (stored.contains_key(name)
            || provider.api_key_env.as_deref().is_none_or(key_present));
        check(
            available,
            &format!(
                "Configured provider {name}: {}",
                if available {
                    "configured"
                } else {
                    "unavailable"
                }
            ),
        );
        usable |= available;
    }
    usable
}
