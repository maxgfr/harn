//! Prompt editor: keys, history, completion and the full-screen picker. Styled terminals
//! show every line of the prompt; plain ones keep a single-line viewport.
mod menu;
mod tty;
mod view;
pub(super) use menu::Files;
use menu::Menu;
use std::{
    io,
    time::{Duration, Instant},
};
pub(super) use tty::{Tty, line_mode, ready, restore_terminal, restore_when_ended, terminal_width};
pub(super) use view::{char_width, cut};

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
    /// Nothing typed for a moment: time to look at the window size and the file list.
    Idle,
    Eof,
}

trait Terminal {
    fn byte(&mut self, escape_pending: bool) -> io::Result<ReadEvent>;
    /// Wake up often while something is about to be ready.
    fn hurry(&mut self, _on: bool) {}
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
    Newline,
    WordLeft,
    WordRight,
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
                // Alt or Ctrl with an arrow.
                b"[1;3D" | b"[1;5D" | b"[1;9D" | b"[5D" => Some(Key::WordLeft),
                b"[1;3C" | b"[1;5C" | b"[1;9C" | b"[5C" => Some(Key::WordRight),
                // Shift, Alt or Ctrl with Enter, from terminals that tell them apart.
                b"[13;2u" | b"[13;3u" | b"[13;5u" | b"[27;2;13~" | b"[27;3;13~" | b"[27;5;13~" => {
                    Some(Key::Newline)
                }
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
    /// Styled terminal: lists under the prompt and one screen row per line.
    rich: bool,
    /// Columns for one row of the prompt.
    room: usize,
    /// Column that Up and Down keep over shorter lines.
    goal: Option<usize>,
    about: Vec<String>,
    files: Files,
    menu: Option<Menu>,
    /// Start of the text whose list Esc closed.
    dismissed: Option<usize>,
    /// The file list is on its way.
    waiting: bool,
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

    /// The text a list can complete: where it starts and whether it names a file.
    fn token(&self) -> Option<(usize, bool)> {
        if self.buffer.first() == Some(&'/') && !self.buffer.iter().any(|c| c.is_whitespace()) {
            return Some((0, false));
        }
        let before = &self.buffer[..self.cursor];
        let start = before.iter().rposition(|c| c.is_whitespace());
        let start = start.map_or(0, |i| i + 1);
        (before.get(start) == Some(&'@') && self.cursor > start + 1).then_some((start, true))
    }

    /// Open, update or close the list for the text at the cursor.
    fn suggest(&mut self) {
        self.menu = None;
        self.waiting = false;
        if !self.rich || self.search.is_some() {
            return;
        }
        let Some((start, files)) = self.token() else {
            self.dismissed = None;
            return;
        };
        if self.dismissed == Some(start) {
            return;
        }
        let items: Vec<(String, String)> = if files {
            let query: String = self.buffer[start + 1..self.cursor].iter().collect();
            let Some(found) = self.files.search(&query) else {
                self.waiting = true;
                return;
            };
            found.into_iter().map(|p| (p, String::new())).collect()
        } else {
            let typed: String = self.buffer.iter().collect();
            let about = self.about.iter().map(String::as_str);
            let about = about.chain(std::iter::repeat(""));
            let all = self.commands.iter().zip(about);
            all.filter(|(name, _)| name.starts_with(&typed))
                .map(|(name, about)| (name.clone(), about.to_owned()))
                .collect()
        };
        self.menu = (!items.is_empty()).then_some(Menu {
            start,
            files,
            items,
            index: 0,
            moved: false,
        });
    }

    /// Put the chosen entry in the prompt.
    fn accept(&mut self, menu: &Menu) {
        let chosen = menu.chosen();
        let mut end = self.buffer.len();
        let mut text = chosen.to_owned();
        if menu.files {
            let rest = &self.buffer[self.cursor..];
            end = self.cursor + rest.iter().take_while(|c| !c.is_whitespace()).count();
            text = if chosen.contains(char::is_whitespace) {
                format!("@\"{chosen}\"")
            } else {
                format!("@{chosen}")
            };
        }
        if end == self.buffer.len() {
            text.push(' ');
        }
        self.buffer.splice(menu.start..end, text.chars());
        self.cursor = menu.start + text.chars().count();
    }

    /// Keys the open list takes. `None` leaves the key to the editor.
    fn menu_key(&mut self, key: &Key) -> Option<()> {
        let mut menu = self.menu.take()?;
        match key {
            Key::Up | Key::Down => {
                menu.step(matches!(key, Key::Down));
                self.menu = Some(menu);
            }
            Key::Control(27) => self.dismissed = Some(menu.start),
            Key::Control(9) => self.accept(&menu),
            Key::Control(13) => {
                let end = if menu.files {
                    self.cursor
                } else {
                    self.buffer.len()
                };
                let from = menu.start + usize::from(menu.files);
                let typed: String = self.buffer[from..end].iter().collect();
                // What is already complete goes as typed, unless another entry was chosen.
                if !menu.moved && menu.items.iter().any(|(name, _)| *name == typed) {
                    return None;
                }
                if menu.files {
                    self.accept(&menu);
                } else {
                    self.buffer = menu.chosen().chars().collect();
                    self.cursor = self.buffer.len();
                    return None;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Move by one character with its accents; plain terminals show them one by one.
    fn step(&mut self, right: bool) {
        loop {
            self.cursor = if right {
                (self.cursor + 1).min(self.buffer.len())
            } else {
                self.cursor.saturating_sub(1)
            };
            if !(self.rich && view::joined(&self.buffer, self.cursor)) {
                return;
            }
        }
    }

    fn step_word(&mut self, right: bool) {
        let space = |editor: &Self| {
            let at = if right {
                editor.buffer.get(editor.cursor)
            } else {
                editor.cursor.checked_sub(1).map(|i| &editor.buffer[i])
            };
            at.map(|c| c.is_whitespace())
        };
        for wanted in [true, false] {
            while space(self) == Some(wanted) {
                self.cursor = if right {
                    self.cursor + 1
                } else {
                    self.cursor - 1
                };
            }
        }
    }

    /// Up and Down move inside the prompt before they recall history.
    fn vertical(&mut self, up: bool) {
        match view::vertical(&self.buffer, self.cursor, self.room, &mut self.goal, up) {
            Some(cursor) => self.cursor = cursor,
            None => {
                self.goal = None;
                self.navigate(up);
            }
        }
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
            self.suggest();
            return None;
        }
        self.interrupt = None;
        if self.menu_key(&key).is_some() {
            return None;
        }
        if matches!(key, Key::Control(9)) && self.search.is_none() {
            self.complete();
            return None;
        }
        self.completion = None;
        if self.search.is_some() {
            self.search_key(key);
            return None;
        }
        if !matches!(key, Key::Up | Key::Down) {
            self.goal = None;
        }
        let edits = matches!(
            key,
            Key::Text(_)
                | Key::Paste(_)
                | Key::Newline
                | Key::Delete
                | Key::Control(4 | 8 | 10 | 11 | 21 | 23 | 127)
        );
        let result = self.edit_key(key);
        if edits {
            self.suggest();
        } else {
            self.waiting = false;
        }
        result
    }

    fn edit_key(&mut self, key: Key) -> Option<Input> {
        match key {
            Key::Text(c) => {
                self.buffer.insert(self.cursor, c);
                self.cursor += 1;
            }
            Key::Paste(text) => {
                self.buffer.splice(self.cursor..self.cursor, text.chars());
                self.cursor += text.chars().count();
            }
            Key::Newline | Key::Control(10) => {
                self.buffer.insert(self.cursor, '\n');
                self.cursor += 1;
            }
            Key::Control(13) => {
                if self.buffer.last() == Some(&'\\') {
                    *self.buffer.last_mut().unwrap() = '\n';
                    self.cursor = self.buffer.len();
                } else {
                    return Some(Input::Submit(self.buffer.iter().collect()));
                }
            }
            Key::Left => self.step(false),
            Key::Right => self.step(true),
            Key::WordLeft => self.step_word(false),
            Key::WordRight => self.step_word(true),
            Key::Home | Key::Control(1) => {
                let line = self.buffer[..self.cursor].iter().rposition(|c| *c == '\n');
                self.cursor = line.map_or(0, |i| i + 1);
            }
            Key::End | Key::Control(5) => {
                let line = self.buffer[self.cursor..].iter().position(|c| *c == '\n');
                self.cursor = line.map_or(self.buffer.len(), |i| self.cursor + i);
            }
            Key::Control(4) if self.buffer.is_empty() => return Some(Input::Eof),
            Key::Delete | Key::Control(4) if self.cursor < self.buffer.len() => {
                let start = self.cursor;
                self.step(true);
                self.buffer.drain(start..self.cursor);
                self.cursor = start;
            }
            Key::Control(8 | 127) if self.cursor > 0 => {
                let end = self.cursor;
                self.step(false);
                self.buffer.drain(self.cursor..end);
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
            Key::Up => self.vertical(true),
            Key::Down => self.vertical(false),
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
        let text: Vec<char> = prefix
            .chars()
            .chain(content.iter().copied())
            .map(|c| match c {
                '\n' => '↵',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        // Drop characters at the start until the cursor fits, in columns.
        let mut place = text[..cursor].iter().map(|&c| char_width(c)).sum::<usize>();
        let mut start = 0;
        while place > columns {
            place -= char_width(text[start]);
            start += 1;
        }
        let mut used = 0;
        let visible: String = text[start..]
            .iter()
            .take_while(|&&c| {
                used += char_width(c);
                used <= columns
            })
            .collect();
        let mut row = format!("\r\x1b[2K{visible}\r");
        if place > 0 {
            row.push_str(&format!("\x1b[{place}C"));
        }
        row
    }
}

/// What a prompt starts with: recall history, commands and their descriptions,
/// files to complete after `@`, dim status lines shown under the input, and text to
/// keep editing. `rich` draws lists and every line of the prompt.
#[derive(Default)]
pub(super) struct Prompt {
    pub history: Vec<String>,
    pub commands: Vec<String>,
    pub about: Vec<String>,
    pub files: Files,
    pub footer: Vec<String>,
    pub text: String,
    pub rich: bool,
}

/// Draws the prompt: every line and a list on styled terminals, one row on plain ones.
struct Painter {
    footer: Vec<String>,
    screen: view::Screen,
    size: (usize, usize),
}

impl Painter {
    /// Status lines of a plain prompt are written once.
    fn open(&self, editor: &Editor, term: &mut impl Terminal) -> io::Result<()> {
        if editor.rich || self.footer.is_empty() {
            return Ok(());
        }
        let columns = term.width().saturating_sub(1);
        let mut lines = String::new();
        for line in &self.footer {
            let line = cut(line, columns);
            lines.push_str(&format!("\r\n\x1b[2K\x1b[2m{line}\x1b[0m"));
        }
        lines.push_str(&format!("\x1b[{}A", self.footer.len()));
        term.write(&lines)
    }

    fn draw(&mut self, editor: &mut Editor, term: &mut impl Terminal) -> io::Result<()> {
        if !editor.rich {
            return term.write(&editor.render(term.width()));
        }
        self.size = (term.width(), term.height());
        let (width, height) = self.size;
        editor.room = view::room(width);
        term.hurry(editor.waiting);
        if let Some(search) = &editor.search {
            let found = search.found.map_or("", |i| editor.history[i].as_str());
            let query = format!("(search)'{}", search.query);
            let row = self.screen.draw_line(&query, &format!("': {found}"), width);
            return term.write(&row);
        }
        let mut below = match &editor.menu {
            Some(menu) => menu.lines(width),
            None => self
                .footer
                .iter()
                .map(|line| (view::cut(line, width.saturating_sub(1)), "\x1b[2m"))
                .collect(),
        };
        below.truncate(height.saturating_sub(2));
        let block = self
            .screen
            .draw(&editor.buffer, editor.cursor, &below, self.size);
        term.write(&block)
    }

    /// Follow a new window size and the arrival of the file list.
    fn idle(&mut self, editor: &mut Editor, term: &mut impl Terminal) -> io::Result<()> {
        let waited = editor.waiting;
        if waited {
            editor.suggest();
        }
        if editor.rich && (waited && !editor.waiting || self.size != (term.width(), term.height()))
        {
            self.draw(editor, term)?;
        }
        Ok(())
    }

    /// Keep the input, clear the lines below it. A mode switch clears the input too: the
    /// next prompt draws it again.
    fn close(&self, editor: &Editor, again: bool, term: &mut impl Terminal) -> io::Result<()> {
        let width = term.width();
        term.write(&match (editor.rich, again) {
            (true, true) => self.screen.clear(width),
            (true, false) => self.screen.close(&editor.buffer, width),
            (false, true) => "\r\x1b[J".into(),
            (false, false) if !self.footer.is_empty() => "\r\n\x1b[J".into(),
            (false, false) => "\r\n".into(),
        })
    }
}

fn edit(term: &mut impl Terminal, prompt: Prompt) -> io::Result<Input> {
    let mut editor = Editor {
        history: prompt.history,
        commands: prompt.commands,
        about: prompt.about,
        files: prompt.files,
        buffer: prompt.text.chars().collect(),
        rich: prompt.rich,
        room: usize::MAX,
        ..Editor::default()
    };
    editor.cursor = editor.buffer.len();
    let mut painter = Painter {
        footer: prompt.footer,
        screen: view::Screen::default(),
        size: (0, 0),
    };
    painter.open(&editor, term)?;
    let mut decoder = Decoder::default();
    painter.draw(&mut editor, term)?;
    loop {
        let key = match term.byte(decoder.escape == [27])? {
            ReadEvent::Byte(b) if decoder.escape == [27] && !matches!(b, b'[' | b'O') => {
                decoder.escape.clear();
                match b {
                    10 | 13 => Some(Key::Newline),
                    b'b' => Some(Key::WordLeft),
                    b'f' => Some(Key::WordRight),
                    b => {
                        editor.key(Key::Control(27), Instant::now());
                        decoder.feed(b)
                    }
                }
            }
            ReadEvent::Byte(b) => decoder.feed(b),
            ReadEvent::Escape => {
                decoder.escape.clear();
                Some(Key::Control(27))
            }
            ReadEvent::Interrupt => {
                decoder = Decoder::default();
                Some(Key::Control(3))
            }
            ReadEvent::Idle => {
                painter.idle(&mut editor, term)?;
                None
            }
            ReadEvent::Eof => return Ok(Input::Eof),
        };
        if let Some(key) = key {
            if let Some(result) = editor.key(key, Instant::now()) {
                painter.close(&editor, matches!(result, Input::Cycle(_)), term)?;
                return Ok(result);
            }
            painter.draw(&mut editor, term)?;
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
        let mut out = format!("\x1b[H\x1b[2J\x1b[1m{}\x1b[0m", cut(title, width));
        if !filter.is_empty() {
            let room = width.saturating_sub(view::text_width(title) + 2);
            let filter = cut(&format!("filter: {filter}"), room);
            out.push_str(&format!("  \x1b[2m{filter}\x1b[0m"));
        }
        out.push_str("\r\n\r\n");
        for (row, &i) in shown.iter().enumerate().skip(top).take(rows) {
            let mark = if Some(i) == current { '●' } else { ' ' };
            let text = cut(&format!(" {mark} {} ", items[i]), width);
            if row == pos {
                out.push_str(&format!("\x1b[7m{text}\x1b[0m\r\n"));
            } else {
                out.push_str(&format!("{text}\r\n"));
            }
        }
        if shown.is_empty() {
            out.push_str("\x1b[2m   no match\x1b[0m\r\n");
        }
        let keys = "↑↓ select · enter choose · esc cancel · type to filter";
        out.push_str(&format!(
            "\x1b[{height};1H\x1b[2m{}\x1b[0m",
            cut(keys, width)
        ));
        screen.0.write(&out)?;
        let event = loop {
            match screen.0.byte(decoder.escape == [27])? {
                // Draw again only for a new window size.
                ReadEvent::Idle
                    if (height, width)
                        == (screen.0.height(), screen.0.width().saturating_sub(1)) => {}
                event => break event,
            }
        };
        let key = match event {
            ReadEvent::Byte(b) if decoder.escape == [27] && !matches!(b, b'[' | b'O') => {
                return Ok(None);
            }
            ReadEvent::Byte(b) => decoder.feed(b),
            ReadEvent::Idle => None,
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
