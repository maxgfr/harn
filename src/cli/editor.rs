//! Single-line viewport over a Unicode prompt, including embedded newlines.
mod tty;
use std::{
    io,
    time::{Duration, Instant},
};
pub(super) use tty::{Tty, line_mode, terminal_width};

#[derive(Debug, PartialEq)]
pub(super) enum Input {
    Submit(String),
    Eof,
    Interrupted,
    /// Shift+Tab: switch the approval mode, keeping the typed text.
    Cycle(String),
}

enum ReadEvent {
    Byte(u8),
    Escape,
    Interrupt,
    Eof,
}

trait Terminal {
    fn byte(&mut self, escape_pending: bool) -> io::Result<ReadEvent>;
    fn width(&self) -> usize;
    fn height(&self) -> usize {
        24
    }
    fn write(&mut self, text: &str) -> io::Result<()>;
}

#[derive(Default)]
struct Decoder {
    escape: Vec<u8>,
    utf8: Vec<u8>,
    paste: Option<Vec<u8>>,
}

enum Key {
    Text(char),
    Paste(String),
    Control(u8),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Delete,
    PageUp,
    PageDown,
    BackTab,
}

impl Decoder {
    fn feed(&mut self, byte: u8) -> Option<Key> {
        if let Some(paste) = &mut self.paste {
            paste.push(byte);
            if !paste.ends_with(b"\x1b[201~") {
                return None;
            }
            paste.truncate(paste.len() - 6);
            let text = String::from_utf8_lossy(paste)
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            self.paste = None;
            return Some(Key::Paste(text));
        }
        if byte.is_ascii_control() {
            self.escape.clear();
        }
        if !self.escape.is_empty() {
            self.escape.push(byte);
            if self.escape.len() == 2 || !(0x40..=0x7e).contains(&byte) && self.escape.len() < 32 {
                return None;
            }
            let key = match &self.escape[1..] {
                b"[A" | b"OA" => Some(Key::Up),
                b"[B" | b"OB" => Some(Key::Down),
                b"[C" | b"OC" => Some(Key::Right),
                b"[D" | b"OD" => Some(Key::Left),
                b"[H" | b"OH" | b"[1~" | b"[7~" => Some(Key::Home),
                b"[F" | b"OF" | b"[4~" | b"[8~" => Some(Key::End),
                b"[3~" => Some(Key::Delete),
                b"[5~" => Some(Key::PageUp),
                b"[6~" => Some(Key::PageDown),
                b"[Z" => Some(Key::BackTab),
                b"[200~" => {
                    self.paste = Some(Vec::new());
                    None
                }
                _ => None,
            };
            self.escape.clear();
            return key;
        }
        if byte == 27 {
            self.escape.push(byte);
            self.utf8.clear();
            return None;
        }
        if byte.is_ascii() {
            self.utf8.clear();
            return Some(if byte.is_ascii_control() {
                Key::Control(byte)
            } else {
                Key::Text(char::from(byte))
            });
        }
        if byte >= 0xc0 {
            self.utf8.clear();
        }
        self.utf8.push(byte);
        match std::str::from_utf8(&self.utf8) {
            Ok(s) => {
                let c = s.chars().next()?;
                self.utf8.clear();
                (!c.is_control()).then_some(Key::Text(c))
            }
            Err(e) if e.error_len().is_some() => {
                self.utf8.clear();
                None
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct Search {
    query: String,
    found: Option<usize>,
}

#[derive(Default)]
struct Editor {
    buffer: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    selected: Option<usize>,
    draft: (Vec<char>, usize),
    search: Option<Search>,
    interrupt: Option<Instant>,
    commands: Vec<String>,
    /// Typed prefix and index of the command Tab last inserted.
    completion: Option<(String, usize)>,
}

impl Editor {
    fn replace(&mut self, index: usize) {
        self.buffer = self.history[index].chars().collect();
        self.cursor = self.buffer.len();
    }

    /// Complete a slash command; repeated Tab cycles through the matches.
    fn complete(&mut self) {
        let (prefix, next) = match self.completion.take() {
            Some((prefix, i)) => (prefix, i + 1),
            None if self.buffer.first() == Some(&'/')
                && !self.buffer.iter().any(|c| c.is_whitespace()) =>
            {
                (self.buffer.iter().collect(), 0)
            }
            None => return,
        };
        let matches: Vec<_> = self
            .commands
            .iter()
            .filter(|c| c.starts_with(&prefix))
            .collect();
        if matches.is_empty() {
            return;
        }
        let index = next % matches.len();
        self.buffer = matches[index].chars().collect();
        if matches.len() == 1 {
            self.buffer.push(' ');
        }
        self.cursor = self.buffer.len();
        self.completion = (matches.len() > 1).then_some((prefix, index));
    }

    fn navigate(&mut self, older: bool) {
        if older {
            let index = self.selected.map_or(0, |i| i + 1);
            if index < self.history.len() {
                if self.selected.is_none() {
                    self.draft = (std::mem::take(&mut self.buffer), self.cursor);
                }
                self.selected = Some(index);
                self.replace(index);
            }
        } else if let Some(index) = self.selected {
            self.selected = index.checked_sub(1);
            if let Some(i) = self.selected {
                self.replace(i);
            } else {
                (self.buffer, self.cursor) = std::mem::take(&mut self.draft);
            }
        }
    }

    fn search_key(&mut self, key: Key) {
        let search = self.search.as_mut().unwrap();
        let mut start = 0;
        match key {
            Key::Text(c) => search.query.push(c),
            Key::Paste(text) => search.query.push_str(&text),
            Key::Control(8 | 127) => {
                search.query.pop();
            }
            Key::Control(18) => start = search.found.map_or(0, |i| i + 1),
            Key::Control(10 | 13) => {
                if let Some(i) = search.found {
                    self.replace(i);
                    self.selected = None;
                }
                self.search = None;
                return;
            }
            Key::Control(7 | 27) => {
                self.search = None;
                return;
            }
            _ => return,
        }
        let found = self
            .history
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, text)| text.contains(&search.query))
            .map(|(i, _)| i);
        if start == 0 || found.is_some() {
            search.found = found;
        }
    }

    fn key(&mut self, key: Key, now: Instant) -> Option<Input> {
        if matches!(key, Key::Control(3)) {
            if self.buffer.is_empty()
                && self.search.is_none()
                && self
                    .interrupt
                    .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
            {
                return Some(Input::Interrupted);
            }
            self.interrupt = Some(now);
            self.buffer.clear();
            self.cursor = 0;
            self.selected = None;
            self.search = None;
            return None;
        }
        self.interrupt = None;
        if matches!(key, Key::Control(9)) && self.search.is_none() {
            self.complete();
            return None;
        }
        self.completion = None;
        if self.search.is_some() {
            self.search_key(key);
            return None;
        }
        match key {
            Key::Text(c) => {
                self.buffer.insert(self.cursor, c);
                self.cursor += 1;
            }
            Key::Paste(text) => {
                self.buffer.splice(self.cursor..self.cursor, text.chars());
                self.cursor += text.chars().count();
            }
            Key::Control(10 | 13) => {
                if self.buffer.last() == Some(&'\\') {
                    *self.buffer.last_mut().unwrap() = '\n';
                    self.cursor = self.buffer.len();
                } else {
                    return Some(Input::Submit(self.buffer.iter().collect()));
                }
            }
            Key::Left => self.cursor = self.cursor.saturating_sub(1),
            Key::Right => self.cursor = (self.cursor + 1).min(self.buffer.len()),
            Key::Home | Key::Control(1) => self.cursor = 0,
            Key::End | Key::Control(5) => self.cursor = self.buffer.len(),
            Key::Control(4) if self.buffer.is_empty() => return Some(Input::Eof),
            Key::Delete | Key::Control(4) if self.cursor < self.buffer.len() => {
                self.buffer.remove(self.cursor);
            }
            Key::Control(8 | 127) if self.cursor > 0 => {
                self.cursor -= 1;
                self.buffer.remove(self.cursor);
            }
            Key::Control(21) => {
                self.buffer.drain(..self.cursor);
                self.cursor = 0;
            }
            Key::Control(11) => self.buffer.truncate(self.cursor),
            Key::Control(23) => {
                let end = self.cursor;
                while self.cursor > 0 && self.buffer[self.cursor - 1].is_whitespace() {
                    self.cursor -= 1;
                }
                while self.cursor > 0 && !self.buffer[self.cursor - 1].is_whitespace() {
                    self.cursor -= 1;
                }
                self.buffer.drain(self.cursor..end);
            }
            Key::Up => self.navigate(true),
            Key::Down => self.navigate(false),
            Key::BackTab => return Some(Input::Cycle(self.buffer.iter().collect())),
            Key::Control(18) => {
                self.search = Some(Search {
                    query: String::new(),
                    found: (!self.history.is_empty()).then_some(0),
                })
            }
            _ => {}
        }
        None
    }

    fn render(&self, width: usize) -> String {
        let (prefix, content, cursor);
        let matched;
        if let Some(search) = &self.search {
            prefix = format!("(search)'{}': ", search.query);
            matched = search
                .found
                .map(|i| self.history[i].chars().collect::<Vec<_>>())
                .unwrap_or_default();
            content = &matched;
            cursor = prefix.chars().count() - 3;
        } else {
            prefix = "› ".into();
            content = &self.buffer;
            cursor = 2 + self.cursor;
        }
        let columns = width.saturating_sub(1);
        let start = cursor.saturating_sub(columns);
        let visible: String = prefix
            .chars()
            .chain(content.iter().copied())
            .skip(start)
            .take(columns)
            .map(|c| match c {
                '\n' => '↵',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let mut row = format!("\r\x1b[2K{visible}\r");
        if cursor > start {
            row.push_str(&format!("\x1b[{}C", cursor - start));
        }
        row
    }
}

/// What a prompt starts with: recall history, Tab commands, dim status lines
/// shown under the input, and text to keep editing.
#[derive(Default)]
pub(super) struct Prompt {
    pub history: Vec<String>,
    pub commands: Vec<String>,
    pub footer: Vec<String>,
    pub text: String,
}

fn edit(term: &mut impl Terminal, prompt: Prompt) -> io::Result<Input> {
    let mut editor = Editor {
        history: prompt.history,
        commands: prompt.commands,
        buffer: prompt.text.chars().collect(),
        ..Editor::default()
    };
    editor.cursor = editor.buffer.len();
    let footer = !prompt.footer.is_empty();
    if footer {
        let columns = term.width().saturating_sub(1);
        let mut lines = String::new();
        for line in &prompt.footer {
            let line: String = line.chars().take(columns).collect();
            lines.push_str(&format!("\r\n\x1b[2K\x1b[2m{line}\x1b[0m"));
        }
        lines.push_str(&format!("\x1b[{}A", prompt.footer.len()));
        term.write(&lines)?;
    }
    let mut decoder = Decoder::default();
    term.write(&editor.render(term.width()))?;
    loop {
        let key = match term.byte(decoder.escape == [27])? {
            ReadEvent::Byte(b) => {
                if decoder.escape == [27] && !matches!(b, b'[' | b'O') {
                    decoder.escape.clear();
                    editor.key(Key::Control(27), Instant::now());
                }
                decoder.feed(b)
            }
            ReadEvent::Escape => {
                decoder.escape.clear();
                Some(Key::Control(27))
            }
            ReadEvent::Interrupt => {
                decoder = Decoder::default();
                Some(Key::Control(3))
            }
            ReadEvent::Eof => return Ok(Input::Eof),
        };
        if let Some(key) = key {
            if let Some(result) = editor.key(key, Instant::now()) {
                // Keep the input line, clear the status lines below it. A mode
                // switch clears the line too: the next prompt redraws it.
                term.write(match (&result, footer) {
                    (Input::Cycle(_), _) => "\r\x1b[J",
                    (_, true) => "\r\n\x1b[J",
                    _ => "\r\n",
                })?;
                return Ok(result);
            }
            term.write(&editor.render(term.width()))?;
        }
    }
}

/// Leaves the alternate screen and shows the cursor again, even on errors.
struct Screen<'a, T: Terminal>(&'a mut T);

impl<T: Terminal> Drop for Screen<'_, T> {
    fn drop(&mut self) {
        let _ = self.0.write("\x1b[?25h\x1b[?1049l");
    }
}

/// Full-screen list on the alternate screen. Arrows move, typing filters,
/// Enter returns an index into `items`, Esc or Ctrl-C cancels.
fn select(
    term: &mut impl Terminal,
    title: &str,
    items: &[String],
    current: Option<usize>,
) -> io::Result<Option<usize>> {
    let screen = Screen(term);
    screen.0.write("\x1b[?1049h\x1b[?25l")?;
    let mut decoder = Decoder::default();
    let (mut filter, mut top) = (String::new(), 0);
    let mut pos = current.unwrap_or(0);
    loop {
        let needle = filter.to_lowercase();
        let shown: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].to_lowercase().contains(&needle))
            .collect();
        pos = pos.min(shown.len().saturating_sub(1));
        let (height, width) = (screen.0.height(), screen.0.width().saturating_sub(1));
        let rows = height.saturating_sub(4).max(1);
        top = top.min(pos).max((pos + 1).saturating_sub(rows));
        let mut out = format!("\x1b[H\x1b[2J\x1b[1m{title}\x1b[0m");
        if !filter.is_empty() {
            out.push_str(&format!("  \x1b[2mfilter: {filter}\x1b[0m"));
        }
        out.push_str("\r\n\r\n");
        for (row, &i) in shown.iter().enumerate().skip(top).take(rows) {
            let mark = if Some(i) == current { '●' } else { ' ' };
            let text: String = format!(" {mark} {} ", items[i])
                .chars()
                .take(width)
                .collect();
            if row == pos {
                out.push_str(&format!("\x1b[7m{text}\x1b[0m\r\n"));
            } else {
                out.push_str(&format!("{text}\r\n"));
            }
        }
        if shown.is_empty() {
            out.push_str("\x1b[2m   no match\x1b[0m\r\n");
        }
        out.push_str(&format!(
            "\x1b[{height};1H\x1b[2m↑↓ select · enter choose · esc cancel · type to filter\x1b[0m"
        ));
        screen.0.write(&out)?;
        let key = match screen.0.byte(decoder.escape == [27])? {
            ReadEvent::Byte(b) if decoder.escape == [27] && !matches!(b, b'[' | b'O') => {
                return Ok(None);
            }
            ReadEvent::Byte(b) => decoder.feed(b),
            ReadEvent::Escape | ReadEvent::Interrupt | ReadEvent::Eof => return Ok(None),
        };
        let last = shown.len().saturating_sub(1);
        match key {
            Some(Key::Up) => pos = pos.saturating_sub(1),
            Some(Key::Down) => pos = (pos + 1).min(last),
            Some(Key::PageUp) => pos = pos.saturating_sub(rows),
            Some(Key::PageDown) => pos = (pos + rows).min(last),
            Some(Key::Home) => pos = 0,
            Some(Key::End) => pos = last,
            Some(Key::Control(10 | 13)) if !shown.is_empty() => return Ok(Some(shown[pos])),
            Some(Key::Control(3 | 4 | 7 | 27)) => return Ok(None),
            Some(Key::Control(8 | 127)) => {
                filter.pop();
            }
            Some(Key::Text(c)) => {
                filter.push(c);
                pos = 0;
            }
            Some(Key::Paste(text)) => {
                filter.push_str(text.lines().next().unwrap_or(""));
                pos = 0;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
