//! Terminal Markdown: headings, lists, quotes, code blocks, tables and inline
//! spans, wrapped to the terminal width. Used only for styled terminal output.

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const ITALIC: &str = "\x1b[3m";
const UNDERLINE: &str = "\x1b[4m";
const STRIKE: &str = "\x1b[9m";
const CODE: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

/// Line-committed renderer for already filtered model text.
/// A zero width disables wrapping.
#[derive(Default)]
pub(super) struct Markdown {
    pending: String,
    fence: Option<String>,
    table: Vec<String>,
    // The last emitted line was blank, or nothing was emitted yet.
    blank: bool,
    width: usize,
}

impl Markdown {
    pub(super) fn new(width: usize) -> Self {
        Self {
            blank: true,
            width,
            ..Self::default()
        }
    }

    pub(super) fn push(&mut self, text: &str) -> String {
        self.pending.push_str(text);
        let mut out = String::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            out.push_str(&self.line(line.trim_end_matches(['\n', '\r'])));
        }
        out
    }

    /// Render the unfinished last line and any buffered table.
    pub(super) fn finish(&mut self) -> String {
        let line = std::mem::take(&mut self.pending);
        let mut out = if line.is_empty() {
            String::new()
        } else {
            self.line(&line)
        };
        out.push_str(&self.table());
        out
    }

    /// The line that is still being written.
    pub(super) fn pending(&self) -> &str {
        &self.pending
    }

    /// Forget a code block left open by a message that is over.
    pub(super) fn close(&mut self) {
        self.fence = None;
    }

    fn line(&mut self, line: &str) -> String {
        let trimmed = line.trim();
        if self.fence.is_none() && trimmed.starts_with('|') {
            self.table.push(trimmed.into());
            return String::new();
        }
        let mut out = self.table();
        out.push_str(&self.render(line));
        out
    }

    fn emit(&mut self, mut text: String) -> String {
        self.blank = false;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    }

    fn wrap(&mut self, first: &str, indent: &str, text: &str) -> String {
        let text = wrap(first, indent, text, self.width);
        self.emit(text)
    }

    fn render(&mut self, line: &str) -> String {
        let trimmed = line.trim_start();
        if let Some(marks) = &self.fence {
            let mark = marks.chars().next().unwrap_or('`');
            if trimmed.starts_with(marks.as_str())
                && trimmed.trim_start_matches(mark).trim().is_empty()
            {
                self.fence = None;
                return String::new();
            }
            return self.emit(format!("{DIM}│{RESET} {CODE}{line}{RESET}"));
        }
        let mark = trimmed.chars().next().unwrap_or(' ');
        let marks: String = trimmed.chars().take_while(|&c| c == mark).collect();
        // Backticks after the opening ones make it a code span on one line.
        if marks.len() >= 3 && (mark == '~' || mark == '`' && !trimmed[marks.len()..].contains('`'))
        {
            let lang = trimmed[marks.len()..].trim().to_string();
            self.fence = Some(marks);
            return if lang.is_empty() {
                String::new()
            } else {
                self.emit(format!("{DIM}{lang}{RESET}"))
            };
        }
        if trimmed.is_empty() {
            if self.blank {
                return String::new();
            }
            self.blank = true;
            return "\n".into();
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let style = match hashes {
                1 => format!("{BOLD}{UNDERLINE}"),
                2 => BOLD.into(),
                _ => format!("{BOLD}{DIM}"),
            };
            let gap = if self.blank { "" } else { "\n" };
            let text = format!("{}{RESET}", inline(trimmed[hashes..].trim(), &style));
            return format!("{gap}{}", self.wrap(&style, "", &text));
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            let bar = format!("{DIM}│{RESET} {ITALIC}");
            let text = format!("{}{RESET}", inline(quote.trim_start(), ITALIC));
            return self.wrap(&bar, &bar, &text);
        }
        let marks = trimmed.chars().filter(|c| !c.is_whitespace());
        if marks.clone().count() >= 3
            && (marks.clone().all(|c| c == '-')
                || marks.clone().all(|c| c == '*')
                || marks.clone().all(|c| c == '_'))
        {
            let columns = if self.width == 0 {
                40
            } else {
                self.width.min(80)
            };
            return self.emit(format!("{DIM}{}{RESET}", "─".repeat(columns)));
        }
        let indent = &line[..line.len() - trimmed.len()];
        if let Some((marker, item)) = list_item(trimmed) {
            let hang = format!("{indent}{}", " ".repeat(visible(&marker) + 1));
            return self.wrap(&format!("{indent}{marker} "), &hang, &inline(item, ""));
        }
        self.wrap(indent, indent, &inline(trimmed, ""))
    }

    /// Draw buffered table rows with aligned columns, or print them as they
    /// came when they do not fit the terminal.
    fn table(&mut self) -> String {
        if self.table.is_empty() {
            return String::new();
        }
        let lines = std::mem::take(&mut self.table);
        let cells: Vec<Vec<String>> = lines.iter().map(|l| cells(l)).collect();
        let rule = |r: &Vec<String>| {
            r.iter()
                .all(|c| c.contains('-') && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        };
        let header = cells.len() > 1 && rule(&cells[1]);
        let rows: Vec<Vec<String>> = cells
            .iter()
            .enumerate()
            .filter(|(i, _)| !(header && *i == 1))
            .map(|(_, r)| r.iter().map(|c| inline(c, "")).collect())
            .collect();
        let mut widths = vec![0; rows.iter().map(Vec::len).max().unwrap_or(0)];
        for row in &rows {
            for (w, cell) in widths.iter_mut().zip(row) {
                *w = (*w).max(visible(cell));
            }
        }
        let total = widths.iter().map(|w| w + 3).sum::<usize>() + 1;
        if self.width > 0 && total > self.width {
            let raw: String = lines.iter().map(|l| format!("{l}\n")).collect();
            return self.emit(raw);
        }
        let border = |l: &str, m: &str, r: &str| {
            let parts: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
            format!("{DIM}{l}{}{r}{RESET}\n", parts.join(m))
        };
        let mut out = border("┌", "┬", "┐");
        for (i, row) in rows.iter().enumerate() {
            out.push_str(&format!("{DIM}│{RESET}"));
            for (j, w) in widths.iter().enumerate() {
                let cell = row.get(j).map_or("", String::as_str);
                let pad = " ".repeat(w - visible(cell));
                if i == 0 && header {
                    out.push_str(&format!(" {BOLD}{cell}{RESET}{pad} {DIM}│{RESET}"));
                } else {
                    out.push_str(&format!(" {cell}{pad} {DIM}│{RESET}"));
                }
            }
            out.push('\n');
            if i == 0 && header && rows.len() > 1 {
                out.push_str(&border("├", "┼", "┤"));
            }
        }
        out.push_str(&border("└", "┴", "┘"));
        self.emit(out)
    }
}

/// The cells of a table row. `\|` is a pipe inside a cell.
fn cells(row: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut chars = row.strip_prefix('|').unwrap_or(row).chars().peekable();
    while let Some(c) = chars.next() {
        let cell = cells.last_mut().unwrap();
        match c {
            '\\' if chars.peek() == Some(&'|') => cell.extend(chars.next()),
            '|' if chars.peek().is_none() => {}
            '|' => cells.push(String::new()),
            c => cell.push(c),
        }
    }
    cells.iter().map(|cell| cell.trim().to_owned()).collect()
}

/// The marker to display and the item text, for bullets, tasks and numbers.
fn list_item(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(item) = line.strip_prefix(bullet) {
            return Some(match item.get(..4) {
                Some("[ ] ") => ("☐".into(), &item[4..]),
                Some("[x] " | "[X] ") => ("☑".into(), &item[4..]),
                _ => ("•".into(), item),
            });
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &line[digits..];
    ((1..=3).contains(&digits) && (rest.starts_with(". ") || rest.starts_with(") ")))
        .then(|| (format!("{DIM}{}{RESET}", &line[..=digits]), &rest[2..]))
}

/// Columns taken by styled text: escape sequences take none.
pub(super) fn visible(text: &str) -> usize {
    let mut escape = false;
    text.chars()
        .filter(|&c| {
            if escape {
                escape = !c.is_ascii_alphabetic();
                false
            } else {
                escape = c == '\x1b';
                !escape
            }
        })
        .map(super::editor::char_width)
        .sum()
}

/// Wrap styled text to `width` columns after `first`. Continuation lines start
/// with `indent` and reopen the styles active where the line broke.
fn wrap(first: &str, indent: &str, text: &str, width: usize) -> String {
    let mut words: Vec<(String, String)> = Vec::new();
    let (mut active, mut word, mut style) = (String::new(), String::new(), String::new());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            let mut seq = String::from(c);
            for next in chars.by_ref() {
                seq.push(next);
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            if seq == RESET {
                active.clear();
            } else {
                active.push_str(&seq);
            }
            word.push_str(&seq);
        } else if c == ' ' {
            if !word.is_empty() {
                words.push((std::mem::take(&mut style), std::mem::take(&mut word)));
            }
            style.clone_from(&active);
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        words.push((style, word));
    }
    let mut out = first.to_string();
    let (mut column, mut started) = (visible(first), false);
    for (style, word) in words {
        let len = visible(&word);
        if started && width > 0 && column + 1 + len > width {
            out.push_str(RESET);
            out.push('\n');
            out.push_str(indent);
            out.push_str(&style);
            column = visible(indent);
            started = false;
        }
        if started {
            out.push(' ');
            column += 1;
        }
        out.push_str(&word);
        column += len;
        started = true;
    }
    out.push('\n');
    out
}

/// `[label](url)` at the start of `text`: the label, the url and the bytes used.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let close = text.find("](")?;
    let end = close + 2 + text[close + 2..].find(')')?;
    let (label, url) = (&text[1..close], &text[close + 2..end]);
    (!label.is_empty() && !label.contains('[') && !url.is_empty() && !url.contains(' '))
        .then_some((label, url, end + 1))
}

/// Whether a span opened by `mark` at the start of `text`, after `prev`, is closed
/// later on. File patterns such as `src/**/*.rs` are not spans.
fn closed(text: &str, mark: &str, prev: char) -> bool {
    let rest = &text[mark.len()..];
    let next = rest.chars().next().unwrap_or(' ');
    let pattern = match mark {
        "**" => next == '/' && prev == '/',
        "*" => matches!(next, '.' | '/' | '*'),
        _ => false,
    };
    !next.is_whitespace()
        && !pattern
        && rest.match_indices(mark).any(|(at, _)| {
            let before = rest[..at].chars().next_back();
            let after = rest[at + mark.len()..].chars().next();
            before.is_some_and(|c| !c.is_whitespace())
                && !(mark == "_" && after.is_some_and(char::is_alphanumeric))
        })
}

/// A code span at the start of `text`: the code and the bytes used. As many backticks
/// close it as opened it.
fn code(text: &str) -> Option<(&str, usize)> {
    let run = |text: &str| text.bytes().take_while(|&b| b == b'`').count();
    let marks = run(text);
    let mut at = marks;
    while let Some(found) = text[at..].find('`') {
        at += found;
        let len = run(&text[at..]);
        if len == marks {
            let code = &text[marks..at];
            let inner = code.strip_prefix(' ').and_then(|c| c.strip_suffix(' '));
            let inner = inner.filter(|c| !c.trim().is_empty());
            return Some((inner.unwrap_or(code), at + marks));
        }
        at += len;
    }
    None
}

/// Style `code`, **bold**, *italic*, ~~strike~~ and links; `base` is the
/// surrounding style, restored after each span.
fn inline(text: &str, base: &str) -> String {
    let (mut bold, mut italic, mut strike) = (false, false, false);
    let restore = |bold: bool, italic: bool, strike: bool| {
        let mut s = format!("{RESET}{base}");
        for (on, code) in [(bold, BOLD), (italic, ITALIC), (strike, STRIKE)] {
            if on {
                s.push_str(code);
            }
        }
        s
    };
    let mut out = String::new();
    let mut rest = text;
    let mut prev = ' ';
    while let Some(c) = rest.chars().next() {
        let next = rest[c.len_utf8()..].chars().next();
        let mut used = c.len_utf8();
        if c == '\\' && next.is_some_and(|n| n.is_ascii_punctuation()) {
            out.extend(next);
            used += 1;
        } else if c == '`' {
            if let Some((code, len)) = code(rest) {
                out.push_str(CODE);
                out.push_str(code);
                out.push_str(&restore(bold, italic, strike));
                used = len;
            } else {
                used = rest.len() - rest.trim_start_matches('`').len();
                out.push_str(&rest[..used]);
            }
        } else if let Some((label, url, len)) = (c == '[').then(|| link(rest)).flatten() {
            let after = restore(bold, italic, strike);
            out.push_str(&format!("{UNDERLINE}{label}{after}"));
            if url != label {
                out.push_str(&format!(" {DIM}({url}){after}"));
            }
            used = len;
        } else if rest.starts_with("**") || rest.starts_with("~~") {
            let flag = if c == '*' { &mut bold } else { &mut strike };
            used = 2;
            if *flag && !prev.is_whitespace() {
                *flag = false;
                out.push_str(&restore(bold, italic, strike));
            } else if !*flag && closed(rest, &rest[..2], prev) {
                *flag = true;
                out.push_str(if c == '*' { BOLD } else { STRIKE });
            } else {
                out.push_str(&rest[..2]);
            }
        } else if (c == '*' || c == '_')
            && if italic {
                !prev.is_whitespace() && !(c == '_' && next.is_some_and(char::is_alphanumeric))
            } else {
                !(c == '_' && prev.is_alphanumeric()) && closed(rest, &rest[..1], prev)
            }
        {
            italic = !italic;
            if italic {
                out.push_str(ITALIC);
            } else {
                out.push_str(&restore(bold, italic, strike));
            }
        } else {
            out.push(c);
        }
        prev = rest[..used].chars().last().unwrap_or(c);
        rest = &rest[used..];
    }
    if bold || italic || strike {
        out.push_str(&restore(false, false, false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        let mut escape = false;
        text.chars()
            .filter(|&c| {
                if escape {
                    escape = !c.is_ascii_alphabetic();
                    false
                } else {
                    escape = c == '\x1b';
                    !escape
                }
            })
            .collect()
    }

    fn render(width: usize, text: &str) -> String {
        let mut md = Markdown::new(width);
        let mut out = md.push(text);
        out.push_str(&md.finish());
        out
    }

    #[test]
    fn styles_complete_lines_only() {
        let mut md = Markdown::new(0);
        assert_eq!(
            md.push("# Title\nsome `x` and **b"),
            "\x1b[1m\x1b[4mTitle\x1b[0m\n"
        );
        assert_eq!(
            md.push("old**\n"),
            "some \x1b[36mx\x1b[0m and \x1b[1mbold\x1b[0m\n"
        );
        assert_eq!(
            md.push("- item\n> q\n"),
            "• item\n\x1b[2m│\x1b[0m \x1b[3mq\x1b[0m\n"
        );
        assert_eq!(md.finish(), "");
    }

    #[test]
    fn code_blocks_hide_fences_and_keep_content_literal() {
        let mut md = Markdown::new(10);
        let out = md.push("```rust\n# not a heading **x** and a long line\n```\nafter\n");
        assert_eq!(
            out,
            "\x1b[2mrust\x1b[0m\n\x1b[2m│\x1b[0m \x1b[36m# not a heading **x** and a long line\x1b[0m\nafter\n"
        );
        assert_eq!(md.push("tail"), "");
        assert_eq!(md.finish(), "tail\n");
    }

    #[test]
    fn tables_align_columns_and_fall_back_when_too_wide() {
        let table = "| Name | Size |\n|---|--:|\n| `a.rs` | 12 |\n| bb | 3 |\nafter\n";
        assert_eq!(
            plain(&render(80, table)),
            "┌──────┬──────┐\n│ Name │ Size │\n├──────┼──────┤\n│ a.rs │ 12   │\n│ bb   │ 3    │\n└──────┴──────┘\nafter\n"
        );
        assert_eq!(
            render(10, "| Name | Size |\n|---|---|\n"),
            "| Name | Size |\n|---|---|\n"
        );
    }

    #[test]
    fn wide_characters_take_two_columns() {
        assert_eq!(
            plain(&render(
                80,
                "| a | b |\n|---|---|\n| ✅ | x |\n| 失敗 | y |\n"
            )),
            "┌──────┬───┐\n│ a    │ b │\n├──────┼───┤\n│ ✅   │ x │\n│ 失敗 │ y │\n└──────┴───┘\n"
        );
        assert_eq!(plain(&render(10, "漢字 漢字 漢字\n")), "漢字 漢字\n漢字\n");
    }

    #[test]
    fn inline_links_italics_and_escapes() {
        assert_eq!(
            plain(&render(0, "See [docs](https://x.dev) or https://y.dev\n")),
            "See docs (https://x.dev) or https://y.dev\n"
        );
        let out = render(0, "an *em* and snake_case_name, 2 * 3 * 4, \\*lit\\*\n");
        assert!(out.contains("\x1b[3mem\x1b[0m"), "{out:?}");
        assert_eq!(plain(&out), "an em and snake_case_name, 2 * 3 * 4, *lit*\n");
        assert!(render(0, "~~old~~\n").contains("\x1b[9mold"));
    }

    #[test]
    fn file_patterns_and_unclosed_marks_stay_as_written() {
        for line in [
            "all of src/**/*.rs, then",
            "src/**/*.rs and tests/**/*.rs",
            "*.rs and *.toml",
            "a ** b ** c",
            "an open **mark",
            "an open ` or ``` mark",
        ] {
            assert_eq!(render(0, &format!("{line}\n")), format!("{line}\n"));
        }
        let out = render(0, "**/undo** reads **src/*.rs**, ***all*** of it\n");
        assert!(out.starts_with("\x1b[1m/undo\x1b[0m reads \x1b[1msrc/*.rs\x1b[0m"));
        assert_eq!(plain(&out), "/undo reads src/*.rs, all of it\n");
    }

    #[test]
    fn a_fence_closed_on_its_line_is_a_code_span() {
        assert_eq!(
            render(0, "```cargo test```\n**next**\n"),
            "\x1b[36mcargo test\x1b[0m\n\x1b[1mnext\x1b[0m\n"
        );
        assert_eq!(plain(&render(0, "use `` a`b `` here\n")), "use a`b here\n");
    }

    #[test]
    fn an_open_block_ends_with_its_message() {
        let mut md = Markdown::new(0);
        md.push("```\ncode");
        // An answer cut at the output limit goes on inside the block.
        assert_eq!(plain(&md.finish()), "│ code\n");
        assert_eq!(plain(&md.push("more\n")), "│ more\n");
        md.close();
        assert_eq!(md.push("text\n"), "text\n");
    }

    #[test]
    fn table_cells_keep_escaped_pipes_and_dashes() {
        assert_eq!(
            plain(&render(
                0,
                "| a | b |\n|---|---|\n| `x \\| y` | - |\n| - | - |\n"
            )),
            "┌───────┬───┐\n│ a     │ b │\n├───────┼───┤\n│ x | y │ - │\n│ -     │ - │\n└───────┴───┘\n"
        );
    }

    #[test]
    fn text_before_a_link_may_start_with_any_character() {
        assert_eq!(
            plain(&render(0, "Voilà : [le guide](https://x.dev)\n")),
            "Voilà : le guide (https://x.dev)\n"
        );
        assert_eq!(plain(&render(0, "](()(\n")), "](()(\n");
    }

    #[test]
    fn lists_wrap_with_a_hanging_indent() {
        assert_eq!(
            plain(&render(
                20,
                "1. alpha beta gamma delta epsilon\n  - [x] done task\n"
            )),
            "1. alpha beta gamma\n   delta epsilon\n  ☑ done task\n"
        );
        assert_eq!(
            plain(&render(12, "> quoted words that wrap\n")),
            "│ quoted\n│ words that\n│ wrap\n"
        );
    }

    #[test]
    fn blank_lines_collapse_and_headings_get_space() {
        assert_eq!(
            plain(&render(0, "a\n\n\n\nb\n## Next\n---\n")),
            format!("a\n\nb\n\nNext\n{}\n", "─".repeat(40))
        );
    }

    #[test]
    fn unfinished_tables_render_at_finish() {
        assert_eq!(
            plain(&render(0, "| a |\n| b |")),
            "┌───┐\n│ a │\n│ b │\n└───┘\n"
        );
    }
}
