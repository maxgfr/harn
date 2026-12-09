//! Filter terminal control sequences at the human display boundary.
use std::io::IsTerminal;

#[derive(Default)]
pub struct Filter(State);
#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Text,
    Escape,
    Intermediate,
    Csi,
    Control,
    ControlEscape,
}

impl Filter {
    pub fn push(&mut self, input: &str) -> String {
        use State::*;
        let mut out = String::new();
        for c in input.chars() {
            self.0 = match (self.0, c) {
                (Control | ControlEscape, '\u{7}' | '\u{9c}') | (ControlEscape, '\\') => Text,
                (Control | ControlEscape, '\x1b') => ControlEscape,
                (Control | ControlEscape, _) => Control,
                (_, '\x1b') => Escape,
                (_, '\u{9b}') | (Escape, '[') => Csi,
                (_, '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}')
                | (Escape, ']' | 'P' | 'X' | '^' | '_') => Control,
                (Csi, '@'..='~') => Text,
                (Csi, _) => Csi,
                (Escape | Intermediate, ' '..='/') => Intermediate,
                (Escape | Intermediate, _) => Text,
                (Text, _) => {
                    if !c.is_control() || matches!(c, '\n' | '\t') {
                        out.push(c);
                    }
                    Text
                }
            };
        }
        out
    }
}
pub fn display(text: &str, tty: bool) -> String {
    if tty {
        Filter::default().push(text)
    } else {
        text.to_owned()
    }
}
pub fn stderr(text: &str) -> String {
    display(text, std::io::stderr().is_terminal())
}
pub fn stdout(text: &str) -> String {
    display(text, std::io::stdout().is_terminal())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_split_across_chunks() {
        let mut filter = Filter::default();
        assert_eq!(filter.push("hello\x1b["), "hello");
        assert_eq!(filter.push("2J\x1b]8;;url"), "");
        assert_eq!(filter.push("\x1b"), "");
        assert_eq!(filter.push("\\link\r\x07\t\n"), "link\t\n");
    }
}
