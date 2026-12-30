//! `harn key`: save provider API keys without putting them on a command line.
use super::args::Result;
use harn::config::{Config, PRESETS, store_key, stored_keys};
use std::io::{self, BufRead, IsTerminal, Read, Write};

const USAGE: &str = "usage: harn key list | harn key set PROVIDER | harn key rm PROVIDER";

/// Read a secret from a hidden terminal prompt, or from piped stdin.
fn read_secret(provider: &str) -> Result<String> {
    let mut key = String::new();
    if io::stdin().is_terminal() {
        use nix::sys::termios::{LocalFlags, SetArg::TCSANOW, tcgetattr, tcsetattr};
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
        // Ctrl-C ends harn here: the echo must come back.
        super::signals::restore_when_interrupted();
        let mut hidden = saved.clone();
        hidden.local_flags.remove(LocalFlags::ECHO);
        eprint!("API key for {provider}: ");
        io::stderr().flush()?;
        tcsetattr(&stdin, TCSANOW, &hidden)?;
        let read = stdin.lock().read_line(&mut key);
        tcsetattr(&stdin, TCSANOW, &saved)?;
        eprintln!();
        read?;
    } else {
        io::stdin().take(64 * 1024).read_to_string(&mut key)?;
    }
    let key = key.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return Err("expected one API key".into());
    }
    Ok(key.into())
}

pub(super) fn command(args: &[String], config: &Config) -> Result<()> {
    match args {
        [list] if list == "list" => {
            let stored = stored_keys()?;
            let names = ["anthropic", "openai", "openrouter"]
                .into_iter()
                .chain(PRESETS.iter().map(|p| p.0))
                .map(String::from)
                .chain(config.providers.keys().cloned())
                .chain(stored.keys().cloned());
            let mut seen = std::collections::BTreeSet::new();
            for name in names.filter(|n| seen.insert(n.clone())) {
                // A configured provider replaces a built-in one of the same name.
                let env = match config.providers.get(&name) {
                    Some(custom) => custom.api_key_env.as_deref(),
                    None => super::doctor::variable(&name),
                };
                let env = env.filter(|v| super::doctor::key_present(v));
                let state = match (env, stored.contains_key(&name)) {
                    (Some(var), true) => format!("{var} (overrides the saved key)"),
                    (Some(var), false) => var.into(),
                    (None, true) => "saved".into(),
                    (None, false) => "-".into(),
                };
                println!("{}", harn::terminal::stdout(&format!("{name:12}{state}")));
            }
        }
        [set, provider] if set == "set" => {
            let path = store_key(provider, Some(&read_secret(provider)?))?;
            eprintln!(
                "Saved the {provider} key in {}",
                harn::terminal::stderr(&path.display().to_string())
            );
        }
        [rm, provider] if rm == "rm" => {
            store_key(provider, None)?;
            eprintln!("Removed the {provider} key");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
