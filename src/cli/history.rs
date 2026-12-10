use super::{args::Result, editor::terminal_width};
use harn::history::History;
use std::{
    io::{self, IsTerminal, Write},
    os::fd::AsFd,
    path::Path,
};

#[derive(Default)]
pub(super) struct Options {
    pub all: bool,
    pub limit: Option<usize>,
    pub clear: bool,
    pub yes: bool,
}

impl Options {
    pub(super) fn run(&self, cwd: &Path, args: &[String], json: bool) -> Result<()> {
        let history = History::new(harn::config::harn_home()?);
        if self.clear {
            if self.all || self.limit.is_some() || !args.is_empty() || json {
                return Err("history --clear accepts only --yes".into());
            }
            if !self.yes {
                if !io::stdin().is_terminal() {
                    return Err(
                        "history --clear requires --yes when stdin is not a terminal".into(),
                    );
                }
                eprint!("Delete all prompt history? [y/N] ");
                io::stderr().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    return Ok(());
                }
            }
            history.clear()?;
        } else {
            if self.yes || args.len() > 1 {
                return Err("usage: harn history [--all] [-n N] [--json] [QUERY]".into());
            }
            self.list(
                &history,
                cwd,
                args.first().map_or("", String::as_str),
                json,
                io::stdout().lock(),
            )?;
        }
        Ok(())
    }

    pub(super) fn list(
        &self,
        history: &History,
        cwd: &Path,
        query: &str,
        json: bool,
        mut out: impl Write + AsFd,
    ) -> Result<()> {
        // Fit rows to a terminal; keep full rows for pipes such as grep.
        let width = if std::io::IsTerminal::is_terminal(&out.as_fd()) {
            terminal_width(&out)
        } else {
            usize::MAX
        };
        let entries = history.entries()?;
        let recent: Vec<_> = entries
            .iter()
            .rev()
            .filter(|e| (self.all || e.cwd == cwd) && e.text.contains(query))
            .take(self.limit.unwrap_or(20))
            .collect();
        for entry in recent.into_iter().rev() {
            if json {
                serde_json::to_writer(&mut out, entry)?;
                writeln!(out)?;
            } else {
                let session: String = entry
                    .session
                    .as_deref()
                    .unwrap_or("-")
                    .chars()
                    .take(8)
                    .collect();
                let first = entry.text.lines().next().unwrap_or("");
                let row = format!(
                    "{:02}:{:02}  {session}  {first}",
                    entry.ts / 3600 % 24,
                    entry.ts / 60 % 60
                );
                let safe = harn::terminal::Filter::default()
                    .push(&row)
                    .replace('\t', " ");
                writeln!(out, "{}", safe.chars().take(width).collect::<String>())?;
            }
        }
        if !json {
            writeln!(out, "resume with: harn -r <session>")?;
        }
        Ok(())
    }
}
