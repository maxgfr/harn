//! Conversation listing, picking, export and removal.
use super::args::Result;
use harn::{
    message::{Block, Role},
    session::{Session, SessionInfo},
};
use serde_json::json;
use std::{
    fs::OpenOptions,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
};

fn matching(cwd: &Path, query: &str) -> Result<Vec<SessionInfo>> {
    let query = query.to_lowercase();
    Ok(Session::list(cwd)?
        .into_iter()
        .filter(|info| {
            query.is_empty()
                || info.label().to_lowercase().contains(&query)
                || info.first_user_line.to_lowercase().contains(&query)
                || info.session.header.id.starts_with(&query)
        })
        .collect())
}

fn line(info: &SessionInfo) -> String {
    let h = &info.session.header;
    format!("{}  {}  {}  {}", h.id, h.created, info.model, info.label())
}

pub(super) fn list(cwd: &Path, query: &str, json: bool, to_stderr: bool) -> Result<()> {
    for info in matching(cwd, query)? {
        let text = if json {
            let h = &info.session.header;
            json!({"id":h.id,"created":h.created,"model":info.model.to_string(),"title":info.title,
                "first_prompt":info.first_user_line,"path":info.session.path})
            .to_string()
        } else {
            line(&info)
        };
        if to_stderr {
            eprintln!("{}", harn::terminal::stderr(&text));
        } else if json {
            println!("{text}");
        } else {
            println!("{}", harn::terminal::stdout(&text));
        }
    }
    Ok(())
}

/// Offer the most recent conversations for this directory, on the full-screen
/// picker when given, else as a numbered list. Empty conversations and the
/// current one are not offered.
pub(super) fn pick(
    cwd: &Path,
    current: Option<&str>,
    picker: Option<&mut super::editor::Tty>,
) -> Result<Option<Session>> {
    let mut all: Vec<_> = Session::list(cwd)?
        .into_iter()
        .filter(|i| Some(i.session.header.id.as_str()) != current && !i.label().is_empty())
        .collect();
    if all.is_empty() {
        return Err("no other conversations in this directory".into());
    }
    all.truncate(if picker.is_some() { 200 } else { 20 });
    let mut rows = Vec::new();
    for info in &all {
        let h = &info.session.header;
        // Header timestamps look like 20261210T105243 (UTC).
        let c = &h.created;
        let date = match (
            c.get(..4),
            c.get(4..6),
            c.get(6..8),
            c.get(9..11),
            c.get(11..13),
        ) {
            (Some(y), Some(m), Some(d), Some(hh), Some(mm)) => format!("{y}-{m}-{d} {hh}:{mm}"),
            _ => c.clone(),
        };
        rows.push(harn::terminal::stderr(&format!(
            "{date}  {}  {}",
            info.label(),
            info.model
        )));
    }
    if let Some(tty) = picker {
        let choice = tty.select("Resume a conversation", &rows, None)?;
        return Ok(choice.map(|i| all.swap_remove(i).session));
    }
    for (i, row) in rows.iter().enumerate() {
        eprintln!("{:>3}. {row}", i + 1);
    }
    eprint!(
        "Resume which conversation? [1-{}, Enter cancels] ",
        all.len()
    );
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    let answer = answer.trim();
    if answer.is_empty() {
        return Ok(None);
    }
    match answer.parse::<usize>() {
        Ok(n) if (1..=all.len()).contains(&n) => Ok(Some(all.swap_remove(n - 1).session)),
        _ => Err(format!("expected a number from 1 to {}", all.len()).into()),
    }
}

pub(super) fn remove(id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("usage: harn sessions rm ID".into());
    }
    let session = Session::open(id)?;
    let id = session.header.id.clone();
    session
        .remove()
        .map_err(|e| format!("cannot remove session {id}: {e}"))?;
    eprintln!("Removed session {id}");
    Ok(())
}

fn fence(text: &str, lang: &str) -> String {
    let mut ticks = 3;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        ticks = ticks.max(run + 1);
    }
    let marks = "`".repeat(ticks);
    format!(
        "{marks}{lang}\n{}\n{marks}\n\n",
        text.trim_end_matches('\n')
    )
}

/// Render a transcript as Markdown. Thinking stays private.
pub(super) fn markdown(session: &Session, title: &str) -> Result<String> {
    let (header, messages, model, _) = session.load()?;
    let mut out = format!(
        "# {title}\n\n- Session: {}\n- Model: {model}\n- Directory: {}\n- Created: {}\n\n",
        header.id,
        header.cwd.display(),
        header.created
    );
    for message in &messages {
        let speaker = match message.role {
            Role::User => "User",
            _ => "Assistant",
        };
        let mut headed = false;
        for block in &message.content {
            match block {
                Block::Text { text } => {
                    if !headed {
                        out.push_str(&format!("## {speaker}\n\n"));
                        headed = true;
                    }
                    out.push_str(text.trim_end());
                    out.push_str("\n\n");
                }
                Block::ToolCall {
                    name, arguments, ..
                } => {
                    out.push_str(&format!("**Tool call: {name}**\n\n"));
                    let args = serde_json::to_string_pretty(arguments)?;
                    out.push_str(&fence(&args, "json"));
                }
                Block::ToolResult {
                    content, is_error, ..
                } => {
                    out.push_str(if *is_error {
                        "**Tool error**\n\n"
                    } else {
                        "**Tool result**\n\n"
                    });
                    out.push_str(&fence(content, ""));
                }
                Block::Image { media_type, .. } => {
                    out.push_str(&format!("*[image {media_type}]*\n\n"))
                }
                Block::Thinking { .. } => {}
            }
        }
    }
    Ok(out)
}

pub(super) fn export(session: &Session, cwd: &Path, path: &str) -> Result<PathBuf> {
    let info = Session::list(&session.header.cwd)?
        .into_iter()
        .find(|i| i.session.header.id == session.header.id);
    let title = info
        .as_ref()
        .map(|i| i.label().to_owned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "harn conversation".into());
    let text = markdown(session, &title)?;
    let explicit = !path.is_empty();
    let path = if explicit {
        cwd.join(path)
    } else {
        cwd.join(format!("harn-{}.md", session.header.id))
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(explicit)
        .create_new(!explicit)
        .open(&path)?;
    file.write_all(text.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::fence;

    #[test]
    fn fences_outgrow_embedded_backticks() {
        assert_eq!(fence("a", "json"), "```json\na\n```\n\n");
        assert_eq!(fence("x ```` y", ""), "`````\nx ```` y\n`````\n\n");
    }
}
