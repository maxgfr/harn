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
    assert!(screen.contains("› a界Xe\u{301}\r\x1b[5C"));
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
        "a".repeat(23)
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
