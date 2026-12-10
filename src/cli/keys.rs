//! `harn key`: save provider API keys without putting them on a command line.
use super::args::Result;
use harn::config::{PRESETS, store_key, stored_keys};
use std::io::{self, BufRead, IsTerminal, Read, Write};

const USAGE: &str = "usage: harn key list | harn key set PROVIDER | harn key rm PROVIDER";

/// Built-in key variables by provider name.
fn variable(provider: &str) -> Option<&'static str> {
    match provider {
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        "openai" => Some("OPENAI_API_KEY"),
        "openrouter" => Some("OPENROUTER_API_KEY"),
        name => PRESETS.iter().find(|p| p.0 == name).map(|p| p.2),
    }
}

/// Read a secret from a hidden terminal prompt, or from piped stdin.
fn read_secret(provider: &str) -> Result<String> {
    let mut key = String::new();
    if io::stdin().is_terminal() {
        use nix::sys::termios::{LocalFlags, SetArg::TCSANOW, tcgetattr, tcsetattr};
        let stdin = io::stdin();
        let saved = tcgetattr(&stdin)?;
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

pub(super) fn command(args: &[String], providers: &[String]) -> Result<()> {
    match args {
        [list] if list == "list" => {
            let stored = stored_keys()?;
            let names = ["anthropic", "openai", "openrouter"]
                .into_iter()
                .chain(PRESETS.iter().map(|p| p.0))
                .map(String::from)
                .chain(providers.iter().cloned())
                .chain(stored.keys().cloned());
            let mut seen = std::collections::BTreeSet::new();
            for name in names.filter(|n| seen.insert(n.clone())) {
                let env = variable(&name).filter(|v| super::doctor::key_present(v));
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
