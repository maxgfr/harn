use super::{args::Result, editor::terminal_width};
use harn::{
    config::{Config, harn_home},
    message::Usage,
    pricing::Prices,
    session::Session,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    process::ExitCode,
};

#[derive(Default)]
pub(super) struct Options {
    pub since: Option<String>,
    pub until: Option<String>,
    pub all: bool,
    pub project: bool,
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 4 | 7) || c.is_ascii_digit())
    {
        return false;
    }
    let year = s[..4].parse::<u32>().unwrap();
    let month = s[5..7].parse::<usize>().unwrap();
    let day = s[8..].parse::<u32>().unwrap();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [
        0,
        31,
        28 + u32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    year > 0 && day > 0 && days.get(month).is_some_and(|last| day <= *last)
}

#[derive(Default, Serialize)]
struct Row {
    group: String,
    #[serde(flatten)]
    usage: Usage,
    turns: usize,
    sessions: usize,
    cache_hit_pct: f64,
    cost_usd: Option<f64>,
    known_cost_usd: f64,
    unknown_turns: usize,
    cost_sources: BTreeSet<String>,
    /// Some transcripts could not be read, so this row may lack turns.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    incomplete: bool,
}

impl Options {
    /// Print the report. The exit code fails when a saved session is missing from it.
    pub fn run(
        &self,
        config: &Config,
        cwd: &Path,
        args: &[String],
        json: bool,
    ) -> Result<ExitCode> {
        let group = args.first().map_or("daily", String::as_str);
        if args.len() > 1 || !matches!(group, "daily" | "monthly" | "session" | "model") {
            return Err("usage group must be daily, monthly, session or model".into());
        }
        if self.all && self.project {
            return Err("--project conflicts with --all".into());
        }
        for date in [&self.since, &self.until].into_iter().flatten() {
            if !valid_date(date) {
                return Err("dates must be valid YYYY-MM-DD values".into());
            }
        }
        if let (Some(a), Some(b)) = (&self.since, &self.until)
            && a > b
        {
            return Err("--since is after --until".into());
        }

        let mut prices = Prices::new(config, harn_home()?);
        let mut rows = BTreeMap::<String, Row>::new();
        let (sessions, mut unread) = Session::for_usage_counted((!self.all).then_some(cwd))?;
        for session in sessions {
            let mut seen = BTreeSet::new();
            let turns = session.usage().and_then(|turns| {
                let dated = |ts: &[u8]| ts.len() >= 8 && ts[..8].iter().all(u8::is_ascii_digit);
                if turns.iter().all(|t| dated(t.timestamp.as_bytes())) {
                    Ok(turns)
                } else {
                    Err(io::Error::other("invalid session timestamp"))
                }
            });
            let turns = match turns {
                Ok(turns) => turns,
                Err(e) => {
                    super::output::status(&format!(
                        "harn: skipped session {}: {e}",
                        session.path.display()
                    ))?;
                    unread += 1;
                    continue;
                }
            };
            for turn in turns {
                let date = format!(
                    "{}-{}-{}",
                    &turn.timestamp[..4],
                    &turn.timestamp[4..6],
                    &turn.timestamp[6..8]
                );
                if self.since.as_ref().is_some_and(|s| date < *s)
                    || self.until.as_ref().is_some_and(|s| date > *s)
                {
                    continue;
                }
                let key = match group {
                    "session" => session.header.id.clone(),
                    "model" => turn.model.to_string(),
                    "monthly" => date[..7].into(),
                    _ => date,
                };
                prices.prepare(&turn.model);
                prices.poll(true);
                let first = seen.insert(key.clone());
                let row = rows.entry(key.clone()).or_insert_with(|| Row {
                    group: key,
                    ..Row::default()
                });
                // A helper reports costs, several times while it works. Its responses are its own.
                let helper = turn.is_helper();
                row.turns += usize::from(!helper);
                row.sessions += usize::from(first);
                row.usage += turn.usage.unwrap_or_default();
                if let Some((cost, source)) = prices.estimate(&turn) {
                    row.known_cost_usd += cost;
                    let source = if helper { "helper" } else { source };
                    row.cost_sources.insert(source.into());
                } else {
                    row.unknown_turns += 1;
                }
            }
        }
        if prices.take_failure() {
            super::output::status(super::output::PRICE_NOTE)?;
        }
        let mut rows: Vec<_> = rows.into_values().collect();
        for row in &mut rows {
            row.cache_hit_pct = row.usage.cache_percent();
            row.incomplete = unread > 0;
            row.cost_usd =
                (row.unknown_turns == 0 && !row.incomplete).then_some(row.known_cost_usd);
        }
        if json {
            super::output::json_line(&rows)?;
        } else {
            print_table(group, &rows, terminal_width(&io::stdout()));
        }
        if unread == 0 {
            return Ok(ExitCode::SUCCESS);
        }
        // A JSON error record would end up after the rows, so only stderr and the code tell.
        super::output::status(&format!(
            "harn: usage is incomplete: {unread} saved session(s) could not be read; repair or remove the files named above"
        ))?;
        Ok(ExitCode::FAILURE)
    }
}

fn print_table(group: &str, rows: &[Row], width: usize) {
    let mut table = vec![
        [
            group, "Input", "Read", "Write", "Output", "Hit%", "USD", "Sess", "Turns",
        ]
        .map(str::to_owned),
    ];
    for r in rows {
        let cost = format!(
            "{:.4}{}{}",
            r.known_cost_usd,
            if r.cost_usd.is_none() { "?" } else { "" },
            if r.cost_sources.contains("reported") {
                "*"
            } else {
                ""
            }
        );
        table.push([
            harn::terminal::Filter::default()
                .push(&r.group)
                .replace(['\n', '\t'], " "),
            r.usage.input.to_string(),
            r.usage.cache_read.to_string(),
            r.usage.cache_write.to_string(),
            r.usage.output.to_string(),
            format!("{:.1}", r.cache_hit_pct),
            cost,
            r.sessions.to_string(),
            r.turns.to_string(),
        ]);
    }
    let widths: [usize; 9] = std::array::from_fn(|i| {
        table
            .iter()
            .map(|r| r[i].chars().count())
            .max()
            .unwrap_or(0)
    });
    let numbers = widths[1..].iter().sum::<usize>() + 8;
    let label = widths[0].min(width.saturating_sub(numbers));
    for r in table {
        // On narrow terminals keep the full group name on its own line.
        if r[0].chars().count() > label {
            println!("{}", r[0]);
            print!("{:label$}", "");
        } else {
            print!("{:label$}", r[0]);
        }
        let mut column = label;
        for i in 1..r.len() {
            if column + widths[i] + 1 > width {
                println!();
                column = 0;
            }
            print!(" {:>w$}", r[i], w = widths[i]);
            column += widths[i] + 1;
        }
        println!();
    }
    if rows.iter().any(|r| r.unknown_turns > 0) {
        println!("? Some turns have unknown prices. USD shows the known subtotal.");
    }
    if rows.iter().any(|r| r.incomplete) {
        println!("? Some saved sessions could not be read. Every total may be too low.");
    }
    if rows.iter().any(|r| r.cost_sources.contains("reported")) {
        println!("* Includes reported Claude Code cost.");
    }
}
