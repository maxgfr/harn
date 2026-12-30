//! Models usable on this machine, for `/model`, `/models` and `harn model`.
use super::doctor::{executable, key_present};
use harn::{
    auth::Store,
    config::{Config, PRESETS, stored_keys},
    provider::ollama,
};

/// A model this machine can run now and a short note on its route.
pub(super) type Choice = (String, String);

/// The current model first, then each usable route without duplicates.
pub(super) fn available(config: &Config, current: &str, account: Option<&str>) -> Vec<Choice> {
    let stored = stored_keys().unwrap_or_default();
    let keyed = |provider: &str, var: &str| key_present(var) || stored.contains_key(provider);
    let mut list: Vec<Choice> = vec![(current.into(), "current".into())];
    let mut add = |model: String, note: &str| {
        if !list.iter().any(|(m, _)| *m == model) {
            list.push((model, note.into()));
        }
    };
    let store = Store::from_env().ok();
    let plan = store
        .as_ref()
        .and_then(|s| s.sign_in_status(account).ok().flatten())
        .is_some_and(|i| i.signed_in && i.plan_scope);
    if plan {
        let models = store
            .as_ref()
            .and_then(|s| s.session(account).ok())
            .and_then(|s| s.models().ok())
            .unwrap_or_default();
        if models.is_empty() {
            add("chatgpt/gpt-6.2-sol".into(), "ChatGPT plan");
        }
        for (slug, name) in models {
            add(format!("chatgpt/{slug}"), &format!("ChatGPT plan · {name}"));
        }
    }
    let claude = std::env::var_os("HARN_CLAUDE_BIN").unwrap_or_else(|| "claude".into());
    if executable(&claude) {
        for alias in ["opus", "sonnet", "haiku", "fable"] {
            add(
                format!("claude-code/{alias}"),
                "Claude plan via the claude CLI",
            );
        }
    }
    if keyed("anthropic", "ANTHROPIC_API_KEY") {
        for model in ["opus-5-6", "sonnet-5-6", "haiku-5-5"] {
            add(format!("anthropic/claude-{model}"), "Anthropic API");
        }
    }
    if keyed("openai", "OPENAI_API_KEY") {
        add("openai/gpt-6.2-sol".into(), "OpenAI API");
    }
    if keyed("openrouter", "OPENROUTER_API_KEY") {
        add(
            "openrouter/anthropic/claude-sonnet-5-6".into(),
            "OpenRouter",
        );
    }
    for (name, _, var, model) in PRESETS {
        if keyed(name, var) {
            add(format!("{name}/{model}"), &format!("{name} key"));
        }
    }
    let local = ollama::Inspector::new(ollama::DEFAULT_BASE, None);
    for model in local.installed_models().unwrap_or_default() {
        add(format!("ollama/{model}"), "local Ollama");
    }
    for (alias, target) in &config.aliases {
        add(alias.clone(), &format!("alias for {target}"));
    }
    list
}

/// Whether harn has a route for this provider name.
pub(super) fn known(config: &Config, provider: &str) -> bool {
    matches!(
        provider,
        "anthropic" | "openai" | "openrouter" | "chatgpt" | "claude-code" | "ollama" | "lmstudio"
    ) || PRESETS.iter().any(|p| p.0 == provider)
        || config.providers.contains_key(provider)
}

/// One row per model for plain listings and the picker.
pub(super) fn rows(list: &[Choice]) -> Vec<String> {
    let width = list
        .iter()
        .map(|(m, _)| m.chars().count())
        .max()
        .unwrap_or(0);
    list.iter()
        .map(|(model, note)| format!("{model:width$}  {note}"))
        .collect()
}
