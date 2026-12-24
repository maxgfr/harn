//! The styled prompt in a real pseudo-terminal: what a person sees on the screen.
use nix::libc;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[path = "support/sse.rs"]
mod mock;

/// Enough of a terminal for what harn writes. It has no last row, so nothing scrolls away.
#[derive(Default)]
struct Screen {
    rows: Vec<Vec<char>>,
    row: usize,
    column: usize,
    pending: Vec<u8>,
    raw: String,
}

impl Screen {
    fn feed(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        let valid = match std::str::from_utf8(&self.pending) {
            Ok(text) => text.len(),
            Err(e) => e.valid_up_to(),
        };
        let text = String::from_utf8(self.pending[..valid].to_vec()).unwrap();
        self.raw.push_str(&text);
        let mut used = 0;
        while let Some(c) = text[used..].chars().next() {
            self.rows.resize(self.rows.len().max(self.row + 1), vec![]);
            if c != '\x1b' {
                self.put(c);
                used += c.len_utf8();
                continue;
            }
            let Some(end) = text[used..].find(|c: char| c.is_ascii_alphabetic()) else {
                break;
            };
            let code = &text[used + 2..used + end];
            self.escape(code, text.as_bytes()[used + end]);
            used += end + 1;
        }
        self.pending.drain(..used);
    }

    fn put(&mut self, c: char) {
        match c {
            '\r' => self.column = 0,
            '\n' => self.row += 1,
            c => {
                let row = &mut self.rows[self.row];
                row.resize(row.len().max(self.column + 1), ' ');
                row[self.column] = c;
                self.column += 1;
            }
        }
    }

    fn escape(&mut self, code: &str, end: u8) {
        let row = &mut self.rows[self.row];
        match end {
            b'A' => self.row -= code.parse::<usize>().unwrap(),
            b'K' if code == "2" => row.clear(),
            b'K' => row.truncate(self.column),
            b'J' => {
                row.truncate(self.column);
                self.rows.truncate(self.row + 1);
            }
            b'C' => self.column += code.parse::<usize>().unwrap(),
            b'm' | b'h' | b'l' => {}
            other => panic!("unexpected escape {code}{}", other as char),
        }
    }

    /// The last `n` rows that show something.
    fn last(&self, n: usize) -> Vec<String> {
        let rows = self.rows.iter().map(|row| row.iter().collect::<String>());
        let mut rows: Vec<String> = rows.map(|row| row.trim_end().to_owned()).collect();
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows.split_off(rows.len().saturating_sub(n))
    }
}

struct Session {
    child: Child,
    terminal: File,
    output: mpsc::Receiver<Vec<u8>>,
    screen: Screen,
}

fn resize(terminal: &File, columns: u16) {
    let size = libc::winsize {
        ws_row: 40,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: the descriptor is an open terminal and `size` outlives the call.
    assert_eq!(
        unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) },
        0
    );
}

impl Session {
    fn start(dir: &Path, url: &str, env: &[(&str, &str)]) -> Self {
        let pty = nix::pty::openpty(None, None).unwrap();
        let (terminal, slave) = (File::from(pty.master), File::from(pty.slave));
        resize(&terminal, 80);
        let dir = dir.canonicalize().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_harn"));
        command
            .env("HARN_HOME", dir.join("harn"))
            .env("HOME", &dir)
            .env("TERM", "xterm-256color")
            .env("ANTHROPIC_BASE_URL", url)
            .env("ANTHROPIC_API_KEY", "fixture-key")
            .env("HARN_MODEL", "anthropic/test")
            .env("HARN_MODE", "tools")
            .env("HARN_OFFLINE", "1")
            .envs(env.iter().copied())
            .current_dir(dir.join("work"))
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        for name in ["NO_COLOR", "HARN_PLAIN", "HARN_SANDBOX", "HARN_FORCE_REPL"] {
            if env.iter().all(|(set, _)| *set != name) {
                command.env_remove(name);
            }
        }
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(|| {
                nix::unistd::setsid()?;
                match libc::ioctl(0, libc::TIOCSCTTY as _, 0) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
        let child = command.spawn().unwrap();
        drop(command);
        let (send, output) = mpsc::channel();
        let mut reader = terminal.try_clone().unwrap();
        thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(n) = reader.read(&mut bytes) {
                if n == 0 || send.send(bytes[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            terminal,
            output,
            screen: Screen::default(),
        }
    }

    fn keys(&mut self, keys: &str) {
        self.terminal.write_all(keys.as_bytes()).unwrap();
    }

    /// Wait until the last rows of the screen are `rows`.
    fn shows(&mut self, rows: &[&str]) {
        self.until(|screen| screen.last(rows.len()) == rows, &rows.join("\n"));
    }

    fn until(&mut self, seen: impl Fn(&Screen) -> bool, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !seen(&self.screen) {
            match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(bytes) => self.screen.feed(&bytes),
                Err(_) if Instant::now() < end => {}
                Err(_) => panic!(
                    "expected:\n{what}\nscreen:\n{}",
                    self.screen.last(60).join("\n")
                ),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work/src/cli/editor")).unwrap();
    for (path, text) in [
        ("src/cli/editor/tty.rs", "a\nb\nc\n"),
        ("my notes.md", "note\n"),
        (".gitignore", "*.log\n"),
        ("edtty.log", "ignored\n"),
    ] {
        std::fs::write(dir.path().join("work").join(path), text).unwrap();
    }
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path().join("work"))
        .status();
    assert!(git.unwrap().success());
    dir
}

fn message(block: Value, delta: Value, stop: &str) -> Vec<Value> {
    vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
        json!({"type":"content_block_delta","index":0,"delta":delta}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":stop},"usage":{"output_tokens":2}}),
        json!({"type":"message_stop"}),
    ]
}

fn text(text: &str) -> Vec<Value> {
    message(
        json!({"type":"text","text":""}),
        json!({"type":"text_delta","text":text}),
        "end_turn",
    )
}

fn bash(command: &str) -> Vec<Value> {
    message(
        json!({"type":"tool_use","id":"call","name":"bash","input":{}}),
        json!({"type":"input_json_delta","partial_json":json!({"command":command}).to_string()}),
        "tool_use",
    )
}

const MODE: &str = "⏵⏵ auto: the model decides (shift+tab to switch)";

#[test]
fn the_command_list_opens_under_the_prompt() {
    let dir = project();
    let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[]);
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
    session.keys("/und");
    session.shows(&[
        "› /und",
        "❯ /undo  Restore files changed by the last turn (git repositories)",
    ]);
    // Esc puts the status lines back.
    session.keys("\x1b");
    session.shows(&["› /und", "anthropic/test · tools · ~/work", MODE]);
    session.keys("\x15/too\r");
    session.until(|s| s.last(9).contains(&"› /tools".into()), "› /tools");
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
}

#[test]
fn the_file_list_finds_scattered_letters() {
    let dir = project();
    let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[]);
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
    session.keys("see @edtty");
    session.shows(&["› see @edtty", "❯ src/cli/editor/tty.rs"]);
    session.keys("\t@notes\r");
    session.shows(&[
        "› see @src/cli/editor/tty.rs @\"my notes.md\"",
        "anthropic/test · tools · ~/work",
        MODE,
    ]);
}

#[test]
fn shell_commands_stream_and_reach_the_model_later() {
    let dir = project();
    let (url, provider) = mock::server(vec![text("noted")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
    session.keys("!pwd | grep -o 'work$'; printf '\\033[31mred'; exit 3\r");
    session.until(|s| s.last(9).contains(&"red".into()), "red");
    let rows = session.screen.last(9);
    let at = rows.iter().position(|row| row == "red").unwrap();
    assert_eq!(rows[at - 1], "work");
    session.until(|s| s.raw.contains("[exit 3 · "), "[exit 3 · ");
    // Nothing happens for a lone mark.
    session.keys("!\r");
    session.keys("go on\r");
    session.until(|s| s.raw.contains("noted"), "noted");
    let request = provider.join().unwrap().remove(0);
    let messages = request["messages"].to_string();
    assert!(
        messages.contains("The user ran a command at the prompt:\\n!pwd"),
        "{messages}"
    );
    assert!(
        messages.contains("work\\n\\u001b[31mred\\n[exit 3 · "),
        "{messages}"
    );
    assert_eq!(
        messages.matches("The user ran a command").count(),
        1,
        "{messages}"
    );
}

#[test]
fn esc_and_ctrl_c_stop_a_shell_command_and_its_children() {
    let dir = project();
    let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[]);
    for (index, key) in ["\x1b", "\x03"].into_iter().enumerate() {
        session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
        let marker = dir.path().join(format!("work/pid{index}"));
        session.keys(&format!("!sleep 600 & echo $! > pid{index}; wait\r"));
        let end = Instant::now() + Duration::from_secs(20);
        let pid = loop {
            if let Ok(pid) = std::fs::read_to_string(&marker)
                .unwrap_or_default()
                .trim()
                .parse()
            {
                break nix::unistd::Pid::from_raw(pid);
            }
            assert!(Instant::now() < end, "the command did not start");
            thread::sleep(Duration::from_millis(20));
        };
        session.keys(key);
        let found = index + 1;
        session.until(
            |s| s.raw.matches("[harn] command cancelled").count() == found,
            "cancelled",
        );
        while nix::sys::signal::kill(pid, None).is_ok() {
            assert!(Instant::now() < end, "the child still runs");
            thread::sleep(Duration::from_millis(20));
        }
    }
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
}

#[test]
fn the_end_of_a_turn_counts_changes_and_diff_shows_them() {
    let dir = project();
    let command = "printf 'a\\nB\\nc\\nd\\n' > src/cli/editor/tty.rs; echo new > extra.txt";
    let (url, provider) = mock::server(vec![bash(command), text("done"), text("hello")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
    session.keys("change it\r");
    session.until(
        |s| s.raw.contains(" · 2 files +3 −1\x1b[0m"),
        "2 files +3 −1",
    );
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    session.keys("/diff\r");
    session.until(|s| s.raw.contains("+B\x1b[0m"), "the diff");
    let rows = session.screen.last(40);
    for row in ["-b", "+B", "+d", "+new"] {
        assert!(rows.contains(&row.into()), "{rows:?}");
    }
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    // A turn without changes says nothing about files.
    session.keys("hi\r");
    session.shows(&["in 300 · out 6 · cache 0%", MODE]);
    assert_eq!(session.screen.raw.matches(" files +").count(), 1);
    provider.join().unwrap();
}

#[test]
fn several_lines_are_drawn_edited_and_resized() {
    let dir = project();
    let (url, provider) = mock::server(vec![text("noted")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", "anthropic/test · tools · ~/work", MODE]);
    // Ctrl+J, Alt+Enter and Shift+Enter as terminals with their own sequence send it.
    session.keys("one\ntwo\x1b\rthree\x1b[13;2ufour");
    let status = ["anthropic/test · tools · ~/work", MODE];
    session.shows(&["› one", "  two", "  three", "  four", status[0], status[1]]);
    session.keys("\x1b[A\x1b[A\x1b[H>");
    session.shows(&["› one", "  >two", "  three", "  four", status[0], status[1]]);
    assert_eq!(session.screen.column, 3);
    // A new width draws the same place again and leaves nothing behind.
    let before = session.screen.last(60).len();
    resize(&session.terminal, 60);
    let drawn = session.screen.raw.len();
    session.until(|s| s.raw.len() > drawn, "a new drawing");
    session.shows(&["› one", "  >two", "  three", "  four", status[0], status[1]]);
    assert_eq!(session.screen.last(60).len(), before);
    session.keys("\r");
    session.until(|s| s.raw.contains("noted"), "noted");
    let request = provider.join().unwrap().remove(0);
    let content = request["messages"][0]["content"].to_string();
    assert!(content.contains("one\\n>two\\nthree\\nfour"), "{content}");
}

#[test]
fn plain_terminals_draw_nothing_new() {
    let dir = project();
    for name in ["NO_COLOR", "HARN_PLAIN"] {
        let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[(name, "1")]);
        session.until(|s| s.raw.contains("› "), "the prompt");
        session.keys("/mo @edtty");
        session.until(|s| s.last(1) == ["› /mo @edtty"], "the typed text");
        thread::sleep(Duration::from_millis(400));
        session.keys("!");
        session.until(|s| s.last(1) == ["› /mo @edtty!"], "the typed text");
        assert!(!session.screen.raw.contains('❯'));
        assert!(!session.screen.raw.contains("\x1b[2m"));
    }
}
