//! The list under the prompt: slash commands with their descriptions.
use super::view::{Line, cut, text_width};

/// Rows shown at once.
const ROWS: usize = 6;

pub(super) struct Menu {
    /// Name and description.
    pub items: Vec<(String, String)>,
    pub index: usize,
    /// Set once the arrows chose an entry.
    pub moved: bool,
}

impl Menu {
    pub(super) fn step(&mut self, down: bool) {
        let count = self.items.len();
        self.index = (self.index + if down { 1 } else { count - 1 }) % count;
        self.moved = true;
    }

    pub(super) fn chosen(&self) -> &str {
        &self.items[self.index].0
    }

    pub(super) fn lines(&self, width: usize) -> Vec<Line> {
        let columns = width.saturating_sub(3).max(1);
        let names = self.items.iter().map(|(name, _)| text_width(name)).max();
        let names = names.unwrap_or(0).min((columns / 2).max(12));
        let top = (self.index + 1).saturating_sub(ROWS);
        let entries = self.items.iter().enumerate().skip(top).take(ROWS);
        entries
            .map(|(i, (name, about))| {
                let mut line = cut(name, names);
                if !about.is_empty() {
                    line.push_str(&" ".repeat(names.saturating_sub(text_width(&line)) + 2));
                    line.push_str(about);
                }
                let (mark, style) = match i == self.index {
                    true => ("❯", "\x1b[1m"),
                    false => (" ", "\x1b[2m"),
                };
                (format!("{mark} {}", cut(&line, columns)), style)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_entries_keep_the_part_that_matters() {
        let menu = |items: &[(&str, &str)]| Menu {
            items: items
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            index: 0,
            moved: false,
        };
        let lines = menu(&[("/undo", "Restore files"), ("/x", "Y")]).lines(20);
        assert_eq!(lines[0].0, "❯ /undo  Restore f…");
        assert_eq!(lines[1].0, "  /x     Y");
        let mut many = menu(&[("/a", ""); 9]);
        assert_eq!(many.lines(20).len(), 6);
        many.step(false);
        assert_eq!(many.index, 8);
        assert!(many.lines(20)[5].0.starts_with('❯'));
        many.step(true);
        assert_eq!(many.index, 0);
    }
}
