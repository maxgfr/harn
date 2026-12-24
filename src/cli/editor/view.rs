//! Styled drawing of the prompt: its lines, and a list or the status lines below it.

/// Pairs of first and last characters that take two columns (Unicode 17).
#[rustfmt::skip]
const WIDE: &[u32] = &[
    0x1100, 0x115f, 0x231a, 0x231b, 0x2329, 0x232a, 0x23e9, 0x23ec, 0x23f0, 0x23f0,
    0x23f3, 0x23f3, 0x25fd, 0x25fe, 0x2614, 0x2615, 0x2630, 0x2637, 0x2648, 0x2653,
    0x267f, 0x267f, 0x268a, 0x268f, 0x2693, 0x2693, 0x26a1, 0x26a1, 0x26aa, 0x26ab,
    0x26bd, 0x26be, 0x26c4, 0x26c5, 0x26ce, 0x26ce, 0x26d4, 0x26d4, 0x26ea, 0x26ea,
    0x26f2, 0x26f3, 0x26f5, 0x26f5, 0x26fa, 0x26fa, 0x26fd, 0x26fd, 0x2705, 0x2705,
    0x270a, 0x270b, 0x2728, 0x2728, 0x274c, 0x274c, 0x274e, 0x274e, 0x2753, 0x2755,
    0x2757, 0x2757, 0x2795, 0x2797, 0x27b0, 0x27b0, 0x27bf, 0x27bf, 0x2b1b, 0x2b1c,
    0x2b50, 0x2b50, 0x2b55, 0x2b55, 0x2e80, 0x3029, 0x302e, 0x303e, 0x3041, 0x3096,
    0x309b, 0x3247, 0x3250, 0xa4c6, 0xa960, 0xa97c, 0xac00, 0xd7a3, 0xf900, 0xfaff,
    0xfe10, 0xfe19, 0xfe30, 0xfe6b, 0xff01, 0xff60, 0xffe0, 0xffe6, 0x16fe0, 0x16fe3,
    0x16ff0, 0x18d1e, 0x18d80, 0x18df2, 0x1aff0, 0x1b2fb, 0x1d300, 0x1d376, 0x1f004, 0x1f004,
    0x1f0cf, 0x1f0cf, 0x1f18e, 0x1f18e, 0x1f191, 0x1f19a, 0x1f200, 0x1f265, 0x1f300, 0x1f320,
    0x1f32d, 0x1f335, 0x1f337, 0x1f37c, 0x1f37e, 0x1f393, 0x1f3a0, 0x1f3ca, 0x1f3cf, 0x1f3d3,
    0x1f3e0, 0x1f3f0, 0x1f3f4, 0x1f3f4, 0x1f3f8, 0x1f43e, 0x1f440, 0x1f440, 0x1f442, 0x1f4fc,
    0x1f4ff, 0x1f53d, 0x1f54b, 0x1f54e, 0x1f550, 0x1f567, 0x1f57a, 0x1f57a, 0x1f595, 0x1f596,
    0x1f5a4, 0x1f5a4, 0x1f5fb, 0x1f64f, 0x1f680, 0x1f6c5, 0x1f6cc, 0x1f6cc, 0x1f6d0, 0x1f6d2,
    0x1f6d5, 0x1f6df, 0x1f6eb, 0x1f6ec, 0x1f6f4, 0x1f6fc, 0x1f7e0, 0x1f7f0, 0x1f90c, 0x1f93a,
    0x1f93c, 0x1f945, 0x1f947, 0x1f9ff, 0x1fa70, 0x1faf8, 0x20000, 0x3fffd,
];
/// Marks and controls that take no column. Rarer scripts count as one column: too wide a
/// guess only wraps early.
#[rustfmt::skip]
const ZERO: &[u32] = &[
    0x300, 0x36f, 0x483, 0x489, 0x591, 0x5bd, 0x5bf, 0x5bf, 0x5c1, 0x5c2, 0x5c4, 0x5c5,
    0x5c7, 0x5c7, 0x610, 0x61a, 0x61c, 0x61c, 0x64b, 0x65f, 0x670, 0x670, 0x6d6, 0x6dc,
    0x6df, 0x6e4, 0x6e7, 0x6e8, 0x6ea, 0x6ed, 0x711, 0x711, 0x730, 0x74a, 0x93a, 0x93a,
    0x93c, 0x93c, 0x941, 0x948, 0x94d, 0x94d, 0x951, 0x957, 0x962, 0x963, 0xe31, 0xe31,
    0xe34, 0xe3a, 0xe47, 0xe4e, 0xeb1, 0xeb1, 0xeb4, 0xebc, 0xec8, 0xece, 0x1160, 0x11ff,
    0x1ab0, 0x1b03, 0x1dc0, 0x1dff, 0x200b, 0x200f, 0x202a, 0x202e, 0x2060, 0x206f,
    0x20d0, 0x20f0, 0x2cef, 0x2cf1, 0x2d7f, 0x2d7f, 0x2de0, 0x2dff, 0x302a, 0x302d,
    0x3099, 0x309a, 0xfe00, 0xfe0f, 0xfe20, 0xfe2f, 0xfeff, 0xfeff, 0xe0001, 0xe007f,
    0xe0100, 0xe01ef,
];

fn within(table: &[u32], c: char) -> bool {
    // An odd position is inside a pair; an even one can still be the start of the next.
    let at = table.partition_point(|&x| x < c as u32);
    at % 2 == 1 || table.get(at) == Some(&(c as u32))
}

/// Columns of a character, never less than what terminals use.
pub(in crate::cli) fn char_width(c: char) -> usize {
    match c {
        ..'\u{300}' | '\u{fe0f}' => 1,
        c if within(ZERO, c) => 0,
        c if within(WIDE, c) => 2,
        _ => 1,
    }
}

pub(super) fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// Whether the character at `at` belongs to the one before it: accents, joined emoji, flags.
pub(super) fn joined(text: &[char], at: usize) -> bool {
    let flag = |c: &char| ('\u{1f1e6}'..='\u{1f1ff}').contains(c);
    let (Some(&c), Some(&before)) = (text.get(at), at.checked_sub(1).and_then(|i| text.get(i)))
    else {
        return false;
    };
    if before == '\n' || c == '\n' {
        return false;
    }
    within(ZERO, c)
        || ('\u{1f3fb}'..='\u{1f3ff}').contains(&c)
        || before == '\u{200d}'
        || flag(&c) && text[..at].iter().rev().take_while(|c| flag(c)).count() % 2 == 1
}

/// Cut `text` to `columns`, with an ellipsis when something is missing.
pub(in crate::cli) fn cut(text: &str, columns: usize) -> String {
    if text_width(text) <= columns {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in text.chars() {
        used += char_width(c);
        if used > columns {
            break;
        }
        out.push(c);
    }
    if columns > 0 {
        out.push('…');
    }
    out
}

/// Columns for the prompt's text: two hold the mark and the last one the cursor.
pub(super) fn room(width: usize) -> usize {
    width.saturating_sub(3).max(1)
}

/// Split the prompt into screen rows of at most `room` columns, between words when it can:
/// `[start, end)` positions. A line break ends its row and belongs to none.
pub(super) fn rows(text: &[char], room: usize) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let (mut start, mut used) = (0, 0);
    // Start of the current word and the columns before it.
    let mut word = (0, 0);
    for (i, &c) in text.iter().enumerate() {
        if c == '\n' {
            rows.push((start, i));
            (start, used, word) = (i + 1, 0, (i + 1, 0));
            continue;
        }
        let width = char_width(c);
        if used + width > room && i > start && !joined(text, i) {
            let (at, before) = match c {
                // The space between two rows is not drawn.
                ' ' => {
                    rows.push((start, i + 1));
                    (start, used, word) = (i + 1, 0, (i + 1, 0));
                    continue;
                }
                _ if word.0 > start => word,
                _ => (i, used),
            };
            rows.push((start, at));
            (start, used, word) = (at, used - before, (at, 0));
        }
        used += width;
        if c == ' ' {
            word = (i + 1, used);
        }
    }
    rows.push((start, text.len()));
    rows
}

/// The row that shows the cursor.
pub(super) fn row_of(rows: &[(usize, usize)], cursor: usize) -> usize {
    rows.partition_point(|(start, _)| *start <= cursor)
        .saturating_sub(1)
}

/// Move `cursor` one row up or down towards column `goal`. `None` leaves the prompt.
pub(super) fn vertical(
    text: &[char],
    cursor: usize,
    room: usize,
    goal: &mut Option<usize>,
    up: bool,
) -> Option<usize> {
    let rows = rows(text, room);
    let row = row_of(&rows, cursor);
    let width = |from: usize, to: usize| text[from..to].iter().map(|c| char_width(*c)).sum();
    let goal = *goal.get_or_insert_with(|| width(rows[row].0, cursor));
    let next = if up {
        row.checked_sub(1)?
    } else {
        (row + 1 < rows.len()).then_some(row + 1)?
    };
    let (start, end) = rows[next];
    // The end of a wrapped row is the start of the next one.
    let last = match rows.get(next + 1) {
        Some((following, _)) if *following == end && end > start => end - 1,
        _ => end,
    };
    let mut at = start;
    while at < last && width(start, at + 1) <= goal {
        at += 1;
    }
    while at > start && joined(text, at) {
        at -= 1;
    }
    Some(at)
}

fn shown(text: &[char], room: usize) -> String {
    let mut line: String = text
        .iter()
        .map(|c| if c.is_control() { ' ' } else { *c })
        .collect();
    if line.ends_with(' ') && text_width(&line) > room {
        line.pop();
    }
    line
}

/// What is on the screen, to draw over it.
#[derive(Default)]
pub(super) struct Screen {
    /// Widths of the rows from the first one to the one with the cursor.
    above: Vec<usize>,
    column: usize,
    /// First visible row of a prompt taller than its space.
    top: usize,
}

/// One line under the prompt: text and style.
pub(super) type Line = (String, &'static str);

impl Screen {
    /// Go back to the first drawn row. Terminals wrap rows again when they get narrower.
    fn home(&self, width: usize) -> String {
        let folded: usize = self
            .above
            .iter()
            .rev()
            .skip(1)
            .map(|w| w.div_ceil(width).max(1))
            .sum();
        match folded + self.column / width {
            0 => "\r".into(),
            n => format!("\r\x1b[{n}A"),
        }
    }

    /// Draw the prompt with `below` under it and leave the cursor at its place.
    pub(super) fn draw(
        &mut self,
        text: &[char],
        cursor: usize,
        below: &[Line],
        (width, height): (usize, usize),
    ) -> String {
        let rows = rows(text, room(width));
        let row = row_of(&rows, cursor);
        let limit = height.saturating_sub(below.len() + 1).clamp(1, 12);
        self.top = self.top.min(row).max((row + 1).saturating_sub(limit));
        self.top = self.top.min(rows.len().saturating_sub(limit));
        let last = rows.len().min(self.top + limit);
        let mut out = self.home(width);
        let mark = |i: usize| match i {
            0 => "› ",
            i if i == self.top || i + 1 == last && last < rows.len() => "… ",
            _ => "  ",
        };
        self.above.clear();
        for (i, &(start, end)) in rows.iter().enumerate().take(last).skip(self.top) {
            let line = shown(&text[start..end], room(width));
            if i <= row {
                self.above.push(2 + text_width(&line));
            }
            let end = if i > self.top { "\r\n" } else { "" };
            out.push_str(&format!("{end}{}{line}\x1b[K", mark(i)));
        }
        for (line, style) in below {
            out.push_str(&format!("\r\n{style}{line}\x1b[0m\x1b[K"));
        }
        out.push_str("\x1b[J");
        let up = last - row - 1 + below.len();
        if up > 0 {
            out.push_str(&format!("\x1b[{up}A"));
        }
        // Printing the start of the row again puts the cursor where this terminal measures it.
        let before = shown(&text[rows[row].0..cursor], room(width));
        self.column = 2 + text_width(&before);
        out.push_str(&format!("\r{}{before}", mark(row)));
        out
    }

    /// Draw one row, for the history search.
    pub(super) fn draw_line(&mut self, before: &str, after: &str, width: usize) -> String {
        let columns = width.saturating_sub(1);
        let mut out = self.home(width);
        let flat = |text: &str| {
            let chars = text.chars().map(|c| match c {
                '\n' => '↵',
                c if c.is_control() => ' ',
                c => c,
            });
            chars.collect::<String>()
        };
        let before = cut(&flat(before), columns);
        let after = cut(&flat(after), columns.saturating_sub(text_width(&before)));
        self.column = text_width(&before);
        self.above = vec![self.column + text_width(&after)];
        out.push_str(&format!("{before}{after}\x1b[J\r{before}"));
        out
    }

    /// Leave the accepted prompt in the scrollback, without the lines under it.
    pub(super) fn close(&self, text: &[char], width: usize) -> String {
        const KEPT: usize = 40;
        let rows = rows(text, room(width));
        let mut out = self.home(width);
        for (i, &(start, end)) in rows.iter().enumerate().take(KEPT) {
            let mark = if i == 0 { "› " } else { "\r\n  " };
            out.push_str(&format!(
                "{mark}{}\x1b[K",
                shown(&text[start..end], room(width))
            ));
        }
        if rows.len() > KEPT {
            let more = rows.len() - KEPT;
            out.push_str(&format!("\r\n\x1b[2m  … +{more} lines\x1b[0m\x1b[K"));
        }
        out.push_str("\r\n\x1b[J");
        out
    }

    /// Remove everything that was drawn.
    pub(super) fn clear(&self, width: usize) -> String {
        format!("{}\x1b[J", self.home(width))
    }
}
