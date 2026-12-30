use super::*;
use std::collections::VecDeque;

struct MockTerminal {
    bytes: VecDeque<u8>,
    output: String,
}

impl Terminal for MockTerminal {
    fn byte(&mut self, escape_pending: bool) -> io::Result<ReadEvent> {
        Ok(match self.bytes.pop_front() {
            Some(b) => ReadEvent::Byte(b),
            None if escape_pending => ReadEvent::Escape,
            None => ReadEvent::Eof,
        })
    }

    fn width(&self) -> usize {
        24
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        self.output.push_str(text);
        Ok(())
    }
}

fn run(bytes: &[u8]) -> (Input, String) {
    let mut term = MockTerminal {
        bytes: bytes.iter().copied().collect(),
        output: String::new(),
    };
    let history = ["new test", "older test", "another prompt"]
        .map(String::from)
        .into();
    let commands = ["/model", "/models", "/mode", "/review"]
        .map(String::from)
        .into();
    let prompt = Prompt {
        history,
        commands,
        ..Prompt::default()
    };
    (edit(&mut term, prompt).unwrap(), term.output)
}

#[test]
fn tab_completes_and_cycles_slash_commands() {
    assert_eq!(run(b"/rev\t\r").0, Input::Submit("/review ".into()));
    assert_eq!(run(b"/mod\t\r").0, Input::Submit("/model".into()));
    assert_eq!(run(b"/mod\t\t\t\r").0, Input::Submit("/mode".into()));
    assert_eq!(run(b"/mod\t\t\t\t\r").0, Input::Submit("/model".into()));
    assert_eq!(run(b"/mod\tx\r").0, Input::Submit("/modelx".into()));
    assert_eq!(run(b"hi /mo\t\r").0, Input::Submit("hi /mo".into()));
    assert_eq!(run(b"/zz\t\r").0, Input::Submit("/zz".into()));
}

#[test]
fn utf8_arrows_deletion_and_cursor_position() {
    let (result, screen) = run("a界e\u{301}\x1b[D\x1b[DX\x1b[C\x1b[3~\r".as_bytes());
    assert_eq!(result, Input::Submit("a界Xe".into()));
    assert!(screen.contains("› a界Xe\u{301}\r\x1b[6C"));
    let (result, _) = run(b"ab\x1b[HX\x1b[FY\x01\x1b[C\x15\x05\x7f\r");
    assert_eq!(result, Input::Submit("ab".into()));
    assert_eq!(
        run(b"first   next  \x17x\x01\x1b[C\x0b\r").0,
        Input::Submit("f".into())
    );
    assert_eq!(
        run("wide 前語  \x17\r".as_bytes()).0,
        Input::Submit("wide ".into())
    );
}

#[test]
fn navigation_preserves_the_unfinished_line_and_cursor() {
    assert_eq!(
        run(b"ab\x1b[D\x1b[A\x1b[A\x1b[B\x1b[BX\r").0,
        Input::Submit("aXb".into())
    );
    assert_eq!(run(b"\x1b[A\x1b[A\r").0, Input::Submit("older test".into()));
}

#[test]
fn reverse_search_previews_cycles_accepts_and_cancels() {
    let (result, screen) = run(b"draft\x12tesx\x7ft\x12\r!\r");
    assert!(screen.contains("(search)'test': new tes"));
    assert_eq!(result, Input::Submit("older test!".into()));
    assert_eq!(
        run(b"draft\x12another\x07!\r").0,
        Input::Submit("draft!".into())
    );
    assert_eq!(
        run(b"draft\x12another\x1b!\r").0,
        Input::Submit("draft!".into())
    );
    assert_eq!(
        run(b"draft\x12missing\r\r").0,
        Input::Submit("draft".into())
    );
}

#[test]
fn paste_is_one_insertion_and_continuation_is_one_submission() {
    let (result, screen) = run(b"AB\x1b[D\x1b[200~one\r\ntwo\n\x03\x1b[201~\r");
    assert_eq!(result, Input::Submit("Aone\ntwo\n\x03B".into()));
    assert!(screen.contains("Aone↵two↵ B"));
    assert!(!screen.contains('\x03'));
    assert_eq!(run(b"one\\\rtwo\r").0, Input::Submit("one\ntwo".into()));
}

#[test]
fn clear_eof_and_horizontal_scroll() {
    assert_eq!(run(b"old\x03new\r").0, Input::Submit("new".into()));
    assert_eq!(run(b"old\x03\x03").0, Input::Interrupted);
    assert_eq!(run(b"\x04").0, Input::Eof);
    let (_, screen) = run(b"abcdefghijklmnopqrstuvwxyz\x01\x05\r");
    assert!(screen.contains("\r\x1b[2Kdefghijklmnopqrstuvwxyz\r\x1b[23C"));
    assert!(screen.contains("\r\x1b[2K\u{203a} abcdefghijklmnopqrstu\r\x1b[2C"));
}

#[test]
fn an_expired_interrupt_starts_a_new_exit_window() {
    let mut editor = Editor::default();
    let first = Instant::now();
    assert_eq!(editor.key(Key::Control(3), first), None);
    let later = first + Duration::from_secs(3);
    assert_eq!(editor.key(Key::Control(3), later), None);
    assert_eq!(editor.key(Key::Control(3), later), Some(Input::Interrupted));
    assert_eq!(run(b"abc\x1b[\x03ok\r").0, Input::Submit("ok".into()));
    assert_eq!(
        run(b"abc\\\x01\rcontinued\r").0,
        Input::Submit("abc\ncontinued".into())
    );
}

#[test]
fn footer_lines_sit_under_the_input_and_shift_tab_keeps_the_text() {
    let mut term = MockTerminal {
        bytes: b"x\x1b[Z".iter().copied().collect(),
        output: String::new(),
    };
    let prompt = Prompt {
        footer: vec!["model · tools".into(), "a".repeat(40)],
        text: "draft ".into(),
        ..Prompt::default()
    };
    assert_eq!(
        edit(&mut term, prompt).unwrap(),
        Input::Cycle("draft x".into())
    );
    assert!(term.output.starts_with(&format!(
        "\r\n\x1b[2K\x1b[2mmodel · tools\x1b[0m\r\n\x1b[2K\x1b[2m{}\x1b[0m\x1b[2A",
        "a".repeat(22) + "…"
    )));
    assert!(term.output.ends_with("\r\x1b[J"));
    let mut term = MockTerminal {
        bytes: b"go\r".iter().copied().collect(),
        output: String::new(),
    };
    let prompt = Prompt {
        footer: vec!["status".into()],
        ..Prompt::default()
    };
    assert_eq!(edit(&mut term, prompt).unwrap(), Input::Submit("go".into()));
    assert!(term.output.ends_with("\r\n\x1b[J"));
}

fn pick(bytes: &[u8], current: Option<usize>) -> (Option<usize>, String) {
    let mut term = MockTerminal {
        bytes: bytes.iter().copied().collect(),
        output: String::new(),
    };
    let items = [
        "zai/glm-5.4",
        "claude-code/sonnet",
        "claude-code/opus",
        "ollama/qwen",
    ]
    .map(String::from);
    let picked = select(&mut term, "Switch model", &items, current).unwrap();
    (picked, term.output)
}

#[test]
fn plain_prompts_and_pickers_count_columns() {
    // Nine columns: the start scrolls away until the cursor fits.
    let editor = Editor {
        buffer: "失敗失敗失敗".chars().collect(),
        cursor: 6,
        ..Editor::default()
    };
    assert_eq!(editor.render(10), "\r\x1b[2K失敗失敗\r\x1b[8C");
    let editor = Editor {
        buffer: "失敗失敗失敗".chars().collect(),
        ..Editor::default()
    };
    assert_eq!(editor.render(10), "\r\x1b[2K› 失敗失\r\x1b[2C");
    let mut term = MockTerminal {
        bytes: b"\r".iter().copied().collect(),
        output: String::new(),
    };
    let items = ["失敗".repeat(40)];
    select(&mut term, "Resume", &items, None).unwrap();
    let row = term.output.split("\x1b[7m").nth(1).unwrap();
    let row = row.split("\x1b[0m").next().unwrap();
    assert!(view::text_width(row) <= 79, "{row}");
}

#[test]
fn select_moves_filters_and_restores_the_screen() {
    let (picked, out) = pick(b"\x1b[B\x1b[B\r", None);
    assert_eq!(picked, Some(2));
    assert!(out.starts_with("\x1b[?1049h"));
    assert!(out.ends_with("\x1b[?25h\x1b[?1049l"));
    assert_eq!(pick(b"\x1b[A\r", Some(3)).0, Some(2));
    assert_eq!(pick(b"claude\x1b[B\r", None).0, Some(2));
    assert_eq!(pick(b"opux\x7fus\r", None).0, None);
    assert_eq!(pick(b"opux\x7f\r", None).0, Some(2));
    let (cancelled, out) = pick(b"\x1b[B\x1b", Some(1));
    assert_eq!(cancelled, None);
    assert!(out.ends_with("\x1b[?1049l"));
    assert_eq!(pick(b"zzz\r\x03", None).0, None);
}

/// A terminal that shows its screen: enough of one for what the styled prompt writes.
struct Glass {
    bytes: VecDeque<u8>,
    width: usize,
    rows: Vec<Vec<char>>,
    at: (usize, usize),
    /// Screens as they were before each key.
    seen: Vec<String>,
}

const WIDE: char = '\0';

impl Glass {
    fn text(&self) -> String {
        let rows = self.rows.iter().map(|row| {
            let line: String = row.iter().filter(|c| **c != WIDE).collect();
            line.trim_end().to_owned()
        });
        rows.collect::<Vec<_>>().join("\n")
    }

    fn put(&mut self, c: char) {
        let width = view::char_width(c);
        if width == 0 {
            return;
        }
        assert!(self.at.1 + width < self.width, "wrote into the last column");
        let row = &mut self.rows[self.at.0];
        row.resize(row.len().max(self.at.1 + width), ' ');
        row[self.at.1] = c;
        if width == 2 {
            row[self.at.1 + 1] = WIDE;
        }
        self.at.1 += width;
    }
}

impl Terminal for Glass {
    fn byte(&mut self, escape_pending: bool) -> io::Result<ReadEvent> {
        self.seen.push(self.text());
        Ok(match self.bytes.pop_front() {
            // Stands for a pause: long enough for a lone Esc or a finished file list.
            Some(0) if escape_pending => ReadEvent::Escape,
            Some(0) => ReadEvent::Idle,
            Some(b) => ReadEvent::Byte(b),
            None => ReadEvent::Eof,
        })
    }

    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        12
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            match c {
                '\r' => self.at.1 = 0,
                '\n' => {
                    self.at.0 += 1;
                    self.rows.resize(self.rows.len().max(self.at.0 + 1), vec![]);
                }
                '\x1b' => {
                    assert_eq!(chars.next(), Some('['));
                    let mut code = String::new();
                    let end = loop {
                        match chars.next().unwrap() {
                            c if c.is_ascii_alphabetic() => break c,
                            c => code.push(c),
                        }
                    };
                    let row = &mut self.rows[self.at.0];
                    match end {
                        'm' => {}
                        'A' => self.at.0 -= code.parse::<usize>().unwrap(),
                        'K' => row.truncate(self.at.1),
                        'J' => {
                            row.truncate(self.at.1);
                            self.rows.truncate(self.at.0 + 1);
                        }
                        other => panic!("unexpected escape {other}"),
                    }
                }
                c => self.put(c),
            }
        }
        Ok(())
    }
}

/// Type into a styled prompt of 30 columns and 12 rows.
fn glass(bytes: &[u8]) -> (Input, Glass) {
    let mut term = Glass {
        bytes: bytes.iter().copied().collect(),
        width: 30,
        rows: vec![vec![]],
        at: (0, 0),
        seen: vec![],
    };
    let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let prompt = Prompt {
        history: strings(&["newest", "older\ntwo lines"]),
        commands: strings(&["/mode", "/model", "/models", "/new"]),
        about: strings(&["Select the runtime mode", "Switch models"]),
        files: Files::known(&["src/cli/editor/tty.rs", "my notes.md", "src/main.rs"]),
        footer: strings(&["status line", "second"]),
        rich: true,
        ..Prompt::default()
    };
    (edit(&mut term, prompt).unwrap(), term)
}

fn screen(bytes: &[u8]) -> (String, (usize, usize)) {
    let (_, term) = glass(bytes);
    (term.text(), term.at)
}

#[test]
fn the_command_list_opens_moves_and_runs() {
    assert_eq!(screen(b"").0, "›\nstatus line\nsecond");
    let (shown, at) = screen(b"/mo");
    assert_eq!(
        shown,
        "› /mo\n❯ /mode    Select the runtim…\n  /model   Switch models\n  /models"
    );
    assert_eq!(at, (0, 5));
    // Down and Up choose; Enter runs the chosen command and the scrollback shows it.
    let (result, term) = glass(b"/mo\x1b[B\r");
    assert_eq!(result, Input::Submit("/model".into()));
    assert_eq!(term.text(), "› /model\n");
    assert_eq!(glass(b"/mo\x1b[A\r").0, Input::Submit("/models".into()));
    // A complete command goes as typed, unless another one was chosen.
    assert_eq!(glass(b"/mode\r").0, Input::Submit("/mode".into()));
    assert_eq!(glass(b"/model\r").0, Input::Submit("/model".into()));
    // Tab inserts and leaves room for an argument.
    assert_eq!(glass(b"/ne\tx\r").0, Input::Submit("/new x".into()));
    assert_eq!(screen(b"/ne\t").0, "› /new\nstatus line\nsecond");
    // Esc closes the list until another command starts; Enter then sends the text.
    let closed = b"/mo\x1b\0d";
    assert_eq!(screen(closed).0, "› /mod\nstatus line\nsecond");
    assert_eq!(glass(b"/mo\x1b\0\r").0, Input::Submit("/mo".into()));
    assert_eq!(screen(b"/mo\x1b\0\x15/n").0, "› /n\n❯ /new");
    // Unknown names, arguments and other text get no list.
    for text in ["/zz", "/mode x", "say /mo", "/usr/bin/env"] {
        let (shown, _) = screen(text.as_bytes());
        assert!(shown.ends_with("\nstatus line\nsecond"), "{shown}");
        let sent = [text.as_bytes(), b"\r"].concat();
        assert_eq!(glass(&sent).0, Input::Submit(text.into()));
    }
}

#[test]
fn history_recall_does_not_open_the_list() {
    let mut term = glass(b"").1;
    term.bytes = b"\x1b[A\x1b[A".iter().copied().collect();
    let prompt = Prompt {
        history: vec!["/mode tools".into(), "/mode".into(), "/new".into()],
        commands: vec!["/mode".into()],
        rich: true,
        ..Prompt::default()
    };
    edit(&mut term, prompt).unwrap();
    assert!(term.text().ends_with("› /mode"), "{}", term.text());
}

#[test]
fn files_complete_after_an_at_sign() {
    let (shown, _) = screen(b"see @edtty");
    assert_eq!(shown, "› see @edtty\n❯ src/cli/editor/tty.rs");
    for accept in [b"\r", b"\t"] {
        let typed = [b"see @edtty".as_slice(), accept, b"now\r"].concat();
        let sent = "see @src/cli/editor/tty.rs now";
        assert_eq!(glass(&typed).0, Input::Submit(sent.into()));
    }
    // A path with spaces is quoted, a complete path is sent as typed.
    let (result, _) = glass(b"@notes\r\r");
    assert_eq!(result, Input::Submit("@\"my notes.md\" ".into()));
    let (result, _) = glass(b"@src/main.rs\r");
    assert_eq!(result, Input::Submit("@src/main.rs".into()));
    // In the middle of a prompt the rest stays.
    let (result, _) = glass(b"a @main b\x1b[D\x1b[D\x1b[D\x7fi\r\r");
    assert_eq!(result, Input::Submit("a @src/main.rs b".into()));
    for text in ["me@main", "@", "@ main", "@zzz"] {
        assert!(screen(text.as_bytes()).0.contains("status line"), "{text}");
    }
}

#[test]
fn line_breaks_show_as_lines_and_arrows_move_inside() {
    let three = b"one\ntwo\x1b\rthree";
    let (shown, at) = screen(three);
    assert_eq!(shown, "› one\n  two\n  three\nstatus line\nsecond");
    assert_eq!(at, (2, 7));
    for newline in ["\n", "\x1b\r", "\x1b[13;2u", "\x1b[27;2;13~", "\\\r"] {
        let (result, _) = glass(format!("a{newline}b\r").as_bytes());
        assert_eq!(result, Input::Submit("a\nb".into()), "{newline:?}");
    }
    // Up keeps the column over a short line, then reaches the history and comes back.
    let typed = |keys: &str| {
        let (result, _) = glass(format!("long line\nab\nlong too{keys}\r").as_bytes());
        match result {
            Input::Submit(text) => text,
            other => panic!("{other:?}"),
        }
    };
    let (up, down) = ("\x1b[A", "\x1b[B");
    assert_eq!(typed(&format!("{up}!")), "long line\nab!\nlong too");
    assert_eq!(typed(&format!("{up}{up}!")), "long lin!e\nab\nlong too");
    assert_eq!(typed(&format!("{up}{up}{up}")), "newest");
    assert_eq!(
        typed(&format!("{up}{up}{up}{down}!")),
        "long lin!e\nab\nlong too"
    );
    // A recalled prompt of two lines is left at its first line.
    assert_eq!(typed(&format!("{up}{up}{up}{up}!")), "older\ntwo lines!");
    assert_eq!(
        typed(&format!("{up}{up}{up}{up}{up}!")),
        "older!\ntwo lines"
    );
    // Home and End stay on the line.
    assert_eq!(typed("\x1b[H>\x1b[A\x1b[F<"), "long line\nab<\n>long too");
}

#[test]
fn arrows_with_alt_or_ctrl_move_by_word() {
    for (left, right) in [
        ("\x1b[1;3D", "\x1b[1;3C"),
        ("\x1b[1;5D", "\x1b[1;5C"),
        ("\x1bb", "\x1bf"),
    ] {
        let keys = format!("one two  three{left}{left}X{right}Y{left}Z\r");
        let (result, _) = glass(keys.as_bytes());
        assert_eq!(result, Input::Submit("one ZXtwoY  three".into()));
        let (result, _) = glass(format!("a{left}{left}b{right}{right}c\r").as_bytes());
        assert_eq!(result, Input::Submit("bac".into()));
    }
}

#[test]
fn long_prompts_wrap_scroll_and_stay_in_the_scrollback() {
    let (shown, at) = screen(b"abcdefghijklmnopqrstuvwxyz0123456789");
    assert_eq!(
        shown,
        "› abcdefghijklmnopqrstuvwxyz0\n  123456789\nstatus line\nsecond"
    );
    assert_eq!(at, (1, 11));
    // Words stay whole when they fit.
    let (shown, at) = screen(b"one two three four five six seven eight");
    let rows: Vec<&str> = shown.lines().take(2).collect();
    assert_eq!(rows, ["› one two three four five six", "  seven eight"]);
    assert_eq!(at, (1, 13));
    let lines: Vec<String> = (1..=50).map(|n| format!("line {n}")).collect();
    let paste = format!("\x1b[200~{}\x1b[201~", lines.join("\r\n"));
    let (shown, at) = screen(paste.as_bytes());
    let rows: Vec<&str> = shown.lines().collect();
    assert_eq!((rows.len(), at), (11, (8, 9)));
    assert_eq!((rows[0], rows[8]), ("… line 42", "  line 50"));
    let (shown, at) = screen(format!("{paste}{}", "\x1b[A".repeat(20)).as_bytes());
    let rows: Vec<&str> = shown.lines().collect();
    assert_eq!((rows[0], rows[8]), ("… line 30", "… line 38"));
    assert_eq!(at, (0, 9));
    // The whole text is sent; the scrollback keeps its start.
    let (result, term) = glass(format!("{paste}\r").as_bytes());
    assert_eq!(result, Input::Submit(lines.join("\n")));
    assert!(term.text().starts_with("› line 1\n  line 2\n"));
    assert!(term.text().ends_with("  line 40\n  … +10 lines\n"));
}

#[test]
fn wide_and_joined_characters_keep_the_cursor_in_place() {
    let (shown, at) = screen("界é🙂x".as_bytes());
    assert_eq!((shown.lines().next(), at), (Some("› 界é🙂x"), (0, 8)));
    assert_eq!(screen("界é🙂x\x1b[D\x1b[D".as_bytes()).1, (0, 5));
    // An accent, a family and a flag are erased as one character.
    for text in ["e\u{301}", "👨\u{200d}👩\u{200d}👧", "🇫🇷", "👍\u{1f3fd}"] {
        let (result, _) = glass(format!("a{text}\x7fb\r").as_bytes());
        assert_eq!(result, Input::Submit("ab".into()), "{text}");
        let (result, _) = glass(format!("a{text}\x1b[Db\r").as_bytes());
        assert_eq!(result, Input::Submit(format!("ab{text}")), "{text}");
    }
    // A wide character never straddles the edge.
    let (shown, _) = screen("界".repeat(14).as_bytes());
    assert_eq!(shown.lines().nth(1), Some("  界"));
}

#[test]
fn a_new_width_draws_over_what_the_terminal_wrapped() {
    let mut screen = view::Screen::default();
    let text: Vec<char> = "0123456789".repeat(5).chars().collect();
    screen.draw(&text, 50, &[], (40, 24));
    // Rows of 39 and 15 columns, the cursor at the end: at 20 columns they take 2 and 1.
    let again = screen.draw(&text, 50, &[], (20, 24));
    assert!(again.starts_with("\r\x1b[2A› "), "{again:?}");
    assert!(screen.clear(20).starts_with("\r\x1b[2A"));
}

#[test]
fn styled_search_and_mode_switch_leave_nothing_behind() {
    let (shown, at) = screen(b"draft\x12old");
    assert_eq!(
        (shown.as_str(), at),
        ("(search)'old': older↵two lin…", (0, 12))
    );
    assert_eq!(
        screen(b"draft\x12old\x07").0,
        "› draft\nstatus line\nsecond"
    );
    let (shown, _) = screen(b"\x12\x1b[200~a\nb\x1b[201~");
    assert_eq!(shown, "(search)'a↵b':");
    let (result, term) = glass(b"a\nb\x1b[Z");
    assert_eq!(result, Input::Cycle("a\nb".into()));
    assert_eq!((term.text(), term.at), (String::new(), (0, 0)));
    assert_eq!(glass(b"a\x03\x03").0, Input::Interrupted);
}
