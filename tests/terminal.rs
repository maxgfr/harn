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
    /// What the alternate screen hides.
    main: Option<(Vec<Vec<char>>, usize, usize)>,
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
        match (code, end) {
            ("?1049", b'h') => {
                self.main = Some((std::mem::take(&mut self.rows), self.row, self.column));
                (self.row, self.column) = (0, 0);
                return;
            }
            ("?1049", b'l') => {
                (self.rows, self.row, self.column) = self.main.take().unwrap();
                return;
            }
            (at, b'H') => {
                let row = at.split(';').next().unwrap().parse().unwrap_or(1);
                (self.row, self.column) = (row - 1, 0);
                return;
            }
            ("2" | "3", b'J') => return self.rows.clear(),
            _ => {}
        }
        self.rows.resize(self.rows.len().max(self.row + 1), vec![]);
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
        Self::with(dir, url, env, &[])
    }

    fn with(dir: &Path, url: &str, env: &[(&str, &str)], args: &[&str]) -> Self {
        let pty = nix::pty::openpty(None, None).unwrap();
        let (terminal, slave) = (File::from(pty.master), File::from(pty.slave));
        resize(&terminal, 80);
        let dir = dir.canonicalize().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_harn"));
        command
            .args(args)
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

const STATUS: &str = "anthropic/test · tools · ~/work";

/// Text that streams in two parts with a pause in between.
fn slow(first: &str, ms: u64, second: &str) -> Vec<Value> {
    let mut events = text(first);
    let delta =
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":second}});
    events.splice(3..3, [json!({"sleep":ms}), delta]);
    events
}

fn skill(dir: &Path) {
    let skill = dir.join("work/.agents/skills/tidy");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: tidy\ndescription: Tidy the project\n---\nTidy.\n",
    )
    .unwrap();
}

#[test]
fn esc_cancels_prompts_skills_and_compaction() {
    let dir = project();
    skill(dir.path());
    let wait = || slow("starting\n", 20_000, "never");
    let (url, provider) = mock::server(vec![text("ready"), wait(), wait(), wait()]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("hello\r");
    session.shows(&["in 100 · out 2 · cache 0%", MODE]);
    for (index, prompt) in ["work", "/tidy now", "/compact"].into_iter().enumerate() {
        session.keys(&format!("{prompt}\r"));
        session.until(
            |s| s.raw.matches("esc to interrupt").count() + s.raw.matches("ctrl-c to").count() > 0,
            "the spinner",
        );
        // The answer started, except for a summary: it stays hidden.
        if prompt == "/compact" {
            thread::sleep(Duration::from_millis(500));
        } else {
            session.until(|s| s.raw.matches("starting").count() > index, "the answer");
        }
        session.keys("\x1b");
        session.until(
            |s| s.raw.matches("harn: turn cancelled").count() == index + 1,
            "turn cancelled",
        );

        session.until(|s| s.last(1) == [MODE], "the prompt");
    }
    assert_eq!(provider.join().unwrap().len(), 4);
}

#[test]
fn typed_lines_show_during_the_answer_and_unread_ones_return() {
    let dir = project();
    let (url, provider) = mock::server(vec![
        bash("sleep 1"),
        slow("first line\nsecond ", 2_000, "half\n"),
        slow("waiting\n", 20_000, "never"),
    ]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("start\r");
    session.until(|s| s.raw.contains("sleep 1…"), "the running command");
    session.keys("check the tests\r");
    session.until(|s| s.raw.contains("↳ sent"), "the queued line");
    // The answer has begun; the unfinished line and new keys share the last row.
    session.until(|s| s.last(2)[0] == "first line", "the first line");
    session.keys("more");
    session.until(
        |s| {
            let last = s.last(2);
            last[0] == "first line" && last[1].contains("second…") && last[1].ends_with("› more")
        },
        "the typed text under the answer",
    );
    session.keys("\x15");
    session.until(|s| s.last(1) == [MODE], "the prompt");
    assert!(session.screen.last(8).contains(&"second half".into()));
    session.keys("again\r");
    session.until(|s| s.raw.contains("waiting"), "waiting");
    session.keys("one\r");
    thread::sleep(Duration::from_millis(100));
    session.keys("two\r");
    thread::sleep(Duration::from_millis(100));
    session.keys("thr");
    session.until(|s| s.raw.contains("› thr"), "the typed text");
    session.keys("\x1b");
    session.until(
        |s| s.last(6)[..3] == ["› one", "  two", "  thr"],
        "the unread lines",
    );
    let requests = provider.join().unwrap();
    assert!(
        requests[1]["messages"]
            .to_string()
            .contains("check the tests")
    );
}

#[test]
fn approvals_ask_on_their_own_line() {
    let dir = project();
    let (url, provider) = mock::server(vec![
        bash("echo yes > asked; sleep 1"),
        bash("echo no > refused"),
        text("done"),
    ]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("\x1b[Z");
    let ask = "⏵⏵ ask: approve each tool call (shift+tab to switch)";
    session.shows(&["›", STATUS, ask]);
    session.keys("go\r");
    let asked = |s: &Screen, command: &str| {
        let last = s.last(1).concat();
        last.starts_with("[harn] allow bash") && last.contains(command) && last.ends_with("[y/N]")
    };
    session.until(|s| asked(s, "asked"), "the first question");
    session.keys("y\r");
    session.until(
        |s| s.last(1).concat().contains("asked; sleep 1…"),
        "the spinner after the answer",
    );
    session.until(|s| asked(s, "refused"), "the second question");
    session.keys("n\r");
    session.until(|s| s.last(1) == [ask], "the prompt");
    assert!(dir.path().join("work/asked").exists());
    assert!(!dir.path().join("work/refused").exists());
    provider.join().unwrap();
}

#[test]
fn undo_restores_the_files_of_the_last_turn() {
    let dir = project();
    let (url, provider) = mock::server(vec![
        bash("echo changed > 'my notes.md'; echo new > extra.txt"),
        text("done"),
    ]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("change it\r");
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    session.keys("/undo\r");
    session.until(
        |s| s.raw.contains("Restored files changed by the last turn"),
        "the restored files",
    );
    let work = dir.path().join("work");
    assert_eq!(
        std::fs::read_to_string(work.join("my notes.md")).unwrap(),
        "note\n"
    );
    assert!(!work.join("extra.txt").exists());
    provider.join().unwrap();
}

#[test]
fn a_new_conversation_leaves_the_files_of_the_last_one_alone() {
    let dir = project();
    let (url, provider) = mock::server(vec![bash("echo new > extra.txt"), text("done")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("change it\r");
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    session.keys("/new\r");
    session.until(|s| s.raw.contains("New conversation"), "the new one");
    session.keys("/undo\r");
    session.until(|s| s.raw.contains("nothing to undo"), "nothing to undo");
    assert!(dir.path().join("work/extra.txt").exists());
    provider.join().unwrap();
}

#[test]
fn ctrl_c_at_the_key_prompt_brings_the_echo_back() {
    use nix::sys::termios::{LocalFlags, tcgetattr};
    let dir = project();
    let args = ["key", "set", "openai"];
    let mut session = Session::with(dir.path(), "http://127.0.0.1:9", &[], &args);
    session.until(|s| s.raw.contains("API key for openai"), "the question");
    let echo = |session: &Session| {
        let flags = tcgetattr(&session.terminal).unwrap().local_flags;
        flags.contains(LocalFlags::ECHO)
    };
    let end = Instant::now() + Duration::from_secs(20);
    while echo(&session) {
        assert!(Instant::now() < end, "the key is hidden");
        thread::sleep(Duration::from_millis(5));
    }
    session.keys("\x03");
    assert!(!session.child.wait().unwrap().success());
    assert!(echo(&session));
}

#[test]
fn pickers_filter_and_give_the_screen_back() {
    let dir = project();
    let (url, provider) = mock::server(vec![text("hello"), text("again")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("/model\r");
    session.until(
        |s| s.last(40).first().is_some_and(|row| row == "Switch model"),
        "the picker",
    );
    session.keys("nothing like it");
    session.until(|s| s.last(40).contains(&"   no match".into()), "no match");
    session.keys("\x1b");
    session.shows(&["›", STATUS, MODE]);
    assert!(session.screen.main.is_none());
    session.keys("first conversation\r");
    session.shows(&["in 100 · out 2 · cache 0%", MODE]);
    session.keys("/new\r");
    session.shows(&["›", STATUS, MODE]);
    session.keys("/resume\r");
    session.until(
        |s| s.main.is_some() && s.last(40).iter().any(|r| r.contains("first conversation")),
        "the conversation",
    );
    session.keys("\r");
    session.until(|s| s.raw.contains("Resumed "), "the resumed conversation");
    session.shows(&["›", STATUS, MODE]);
    session.keys("go on\r");
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    let requests = provider.join().unwrap();
    assert!(
        requests[1]["messages"]
            .to_string()
            .contains("first conversation")
    );
}

#[test]
fn a_mode_switch_is_kept_without_another_prompt() {
    let dir = project();
    let (url, provider) = mock::server(vec![text("hello")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("hi\r");
    session.shows(&["in 100 · out 2 · cache 0%", MODE]);
    provider.join().unwrap();
    session.keys("/mode freehand\r/new\r/mode tools\r/resume\r");
    session.until(|s| s.main.is_some(), "the picker");
    session.keys("\r");
    session.until(|s| s.raw.contains(", freehand mode)"), "the recorded mode");
}

#[test]
fn custom_commands_complete_before_the_first_prompt() {
    let dir = project();
    let commands = dir.path().join("harn/commands");
    std::fs::create_dir_all(&commands).unwrap();
    std::fs::write(
        commands.join("shipit.md"),
        "---\ndescription: Ship the work\n---\nShip it.\n",
    )
    .unwrap();
    let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("/ship");
    session.shows(&["› /ship", "❯ /shipit  Ship the work"]);
}

#[test]
fn sigterm_gives_the_terminal_back() {
    use nix::sys::termios::{LocalFlags, tcgetattr};
    let dir = project();
    let (url, _provider) = mock::server(vec![slow("waiting\n", 20_000, "never")]);
    for prompt in ["", "wait\r"] {
        let mut session = Session::start(dir.path(), &url, &[]);
        let before = tcgetattr(&session.terminal).unwrap().local_flags;
        assert!(before.contains(LocalFlags::ICANON | LocalFlags::ECHO));
        session.shows(&["›", STATUS, MODE]);
        session.keys(prompt);
        if !prompt.is_empty() {
            session.until(|s| s.raw.contains("waiting"), "waiting");
        }
        let during = tcgetattr(&session.terminal).unwrap().local_flags;
        assert!(!during.contains(LocalFlags::ICANON));
        let pid = nix::unistd::Pid::from_raw(session.child.id() as i32);
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
        let status = if prompt.is_empty() {
            session.until(
                |s| s.raw.ends_with("\x1b[?2004l\x1b[?25h"),
                "the restored screen",
            );
            session.child.wait().unwrap()
        } else {
            // The turn is closed first, with what it started.
            session.until(|s| s.raw.contains("turn cancelled"), "the closed turn");
            session.child.wait().unwrap()
        };
        let after = tcgetattr(&session.terminal).unwrap().local_flags;
        // The kernel sets this one while unread input waits.
        let after = after.difference(LocalFlags::PENDIN);
        assert_eq!(after, before);
        use std::os::unix::process::ExitStatusExt;
        if prompt.is_empty() {
            assert_eq!(status.signal(), Some(libc::SIGTERM));
        } else {
            assert_eq!(status.code(), Some(128 + libc::SIGTERM));
        }
    }
}

#[test]
fn sigterm_ends_a_turn_that_waits_for_a_trust_review() {
    let dir = project();
    let config = dir.path().join("work/.harn/config.json");
    let hook = |command: &str| {
        let group = json!([{"hooks":[{"type":"command","command":command}]}]);
        let text = json!({"hooks":{"Stop":group}}).to_string();
        std::fs::write(&config, text).unwrap();
    };
    std::fs::create_dir(config.parent().unwrap()).unwrap();
    hook("true");
    let mut trust = Session::with(dir.path(), "http://127.0.0.1:9", &[], &["trust", "--yes"]);
    assert!(trust.child.wait().unwrap().success());
    let mut session = Session::start(dir.path(), "http://127.0.0.1:9", &[]);
    session.shows(&["›", STATUS, MODE]);
    hook("false");
    session.keys("go\r");
    session.until(|s| s.raw.contains("[y/N]"), "the review");
    let pid = nix::unistd::Pid::from_raw(session.child.id() as i32);
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = session.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < end, "it waits for an answer");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(128 + libc::SIGTERM));
}

#[test]
fn the_prompt_of_the_command_line_can_be_cancelled_and_steered() {
    let dir = project();
    let (url, _provider) = mock::server(vec![slow("waiting\n", 20_000, "never")]);
    let mut session = Session::with(dir.path(), &url, &[], &["--repl", "start"]);
    session.until(|s| s.raw.contains("waiting"), "waiting");
    session.keys("later\r");
    session.until(|s| s.raw.contains("↳ sent"), "the queued line");
    session.keys("\x1b");
    session.until(|s| s.raw.contains("harn: turn cancelled"), "turn cancelled");
    // The input was billed, and the text that was shown stays in the conversation.
    session.shows(&["› later", STATUS, "in 100 · out 13 · cache 0%", MODE]);
    let sessions = dir.path().join("harn/sessions");
    let folder = std::fs::read_dir(sessions).unwrap().next().unwrap();
    let saved = std::fs::read_dir(folder.unwrap().path())
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap_or_default())
        .any(|text| text.contains("waiting"));
    assert!(saved);
}

#[test]
fn failures_of_calls_that_run_together_name_their_own_file() {
    let dir = project();
    let mut both = Vec::new();
    for (index, path) in ["first.txt", "second.txt"].into_iter().enumerate() {
        let input = json!({"path":path}).to_string();
        both.extend([
            json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":path,"name":"read","input":{}}}),
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":input}}),
            json!({"type":"content_block_stop","index":index}),
        ]);
    }
    let mut events = bash("");
    events.splice(1..4, both);
    let (url, provider) = mock::server(vec![events, text("done")]);
    let mut session = Session::start(dir.path(), &url, &[]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("read them\r");
    session.shows(&["in 200 · out 4 · cache 0%", MODE]);
    for path in ["first.txt", "second.txt"] {
        assert!(
            session.screen.raw.contains(&format!("✗ read: {path} — ")),
            "{path}"
        );
    }
    provider.join().unwrap();
}

#[test]
fn resuming_keeps_an_explicit_tool_list() {
    let dir = project();
    let (url, provider) = mock::server(vec![text("hello")]);
    let mut session = Session::start(dir.path(), &url, &[("HARN_MODE", "freehand")]);
    session.shows(&["›", "anthropic/test · freehand · ~/work", MODE]);
    session.keys("hi\r");
    session.until(
        |s| s.raw.contains("out 2 · cache 0%"),
        "the end of the turn",
    );
    provider.join().unwrap();
    drop(session);
    let mut session = Session::with(dir.path(), &url, &[], &["--tools", "read"]);
    session.shows(&["›", STATUS, MODE]);
    session.keys("/resume\r");
    session.until(|s| s.main.is_some(), "the picker");
    session.keys("\r");
    session.until(|s| s.raw.contains(", tools mode)"), "the tools mode");
}
