//! `harn mcp` over pipes, against a local provider.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

#[allow(dead_code)]
#[path = "support/sse.rs"]
mod mock;

type Requests = Arc<Mutex<Vec<Value>>>;

/// Answers each request with `reply`, several at the same time.
fn provider(reply: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static) -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (reply, requests) = (Arc::new(reply), Requests::default());
    let seen = requests.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let (reply, seen) = (reply.clone(), seen.clone());
            thread::spawn(move || {
                let mut stream = stream.unwrap();
                let request = mock::read_request(&mut stream);
                seen.lock().unwrap().push(request.clone());
                let body: String = reply(&request)
                    .iter()
                    .map(|event| format!("data: {event}\n\n"))
                    .collect();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (url, requests)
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
    let args = json!({"command":command,"description":"Run it"}).to_string();
    message(
        json!({"type":"tool_use","id":"t1","name":"bash","input":{}}),
        json!({"type":"input_json_delta","partial_json":args}),
        "tool_use",
    )
}

/// The prompt of a request: its last user text that is not a note from harn.
fn prompt(request: &Value) -> String {
    let messages = request["messages"].as_array().unwrap();
    let texts = messages
        .iter()
        .rev()
        .filter(|m| m["role"] == "user")
        .flat_map(|m| m["content"].as_array().unwrap())
        .filter_map(|b| b["text"].as_str());
    let mut own = texts.filter(|t| !t.starts_with("[harn] "));
    own.next().unwrap_or("").to_owned()
}

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<Value>,
    next: u64,
    modern: bool,
}

struct Setup {
    dir: tempfile::TempDir,
    url: String,
}

impl Setup {
    fn new(url: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("work")).unwrap();
        Self {
            dir,
            url: url.into(),
        }
    }

    fn work(&self) -> std::path::PathBuf {
        self.dir.path().join("work").canonicalize().unwrap()
    }

    fn config(&self, config: Value) {
        std::fs::create_dir_all(self.dir.path().join("harn")).unwrap();
        std::fs::write(self.dir.path().join("harn/config.json"), config.to_string()).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harn"));
        command
            .env("HARN_HOME", self.dir.path().join("harn"))
            .env("HOME", self.dir.path())
            .env("ANTHROPIC_BASE_URL", &self.url)
            .env("ANTHROPIC_API_KEY", "fixture-key")
            .env("HARN_MODEL", "anthropic/test")
            .env("HARN_MODE", "tools")
            .env("HARN_OFFLINE", "1")
            .env_remove("HARN_SANDBOX")
            .env_remove("HARN_FORCE_REPL")
            .env_remove("HARN_DEPTH")
            .current_dir(self.work());
        command
    }

    fn start(&self, args: &[&str], modern: bool) -> Client {
        self.start_with(self.command().args(["mcp"]).args(args), modern)
    }

    fn start_with(&self, command: &mut Command, modern: bool) -> Client {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (send, lines) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                // Nothing but protocol messages.
                let message: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(message["jsonrpc"], "2.0", "{line}");
                if send.send(message).is_err() {
                    break;
                }
            }
        });
        Client {
            stdin: child.stdin.take(),
            child,
            lines,
            next: 0,
            modern,
        }
    }
}

impl Client {
    fn write(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
    }

    fn request(&mut self, method: &str, mut params: Value) -> u64 {
        self.next += 1;
        if self.modern {
            params["_meta"]["io.modelcontextprotocol/protocolVersion"] = "2026-07-28".into();
            params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!({});
        }
        let id = self.next;
        self.write(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string());
        id
    }

    fn read(&self) -> Value {
        let wait = Duration::from_secs(30);
        self.lines.recv_timeout(wait).expect("no message")
    }

    /// The answer to a request, in order.
    fn ask(&mut self, method: &str, params: Value) -> Value {
        let id = self.request(method, params);
        let answer = self.read();
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    fn call(&mut self, arguments: Value) -> Value {
        let answer = self.ask("tools/call", json!({"name":"harn","arguments":arguments}));
        answer["result"].clone()
    }

    /// Close stdin and wait for the end; the messages that were left.
    fn leave(mut self) -> Vec<Value> {
        drop(self.stdin.take());
        let end = Instant::now() + Duration::from_secs(20);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < end, "the server stays");
            thread::sleep(Duration::from_millis(20));
        }
        self.lines.iter().collect()
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "timeout: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

/// A command that writes its process ID and then blocks.
const BLOCK: &str = "echo $$ > pid.tmp && mv pid.tmp pid; sleep 60; echo late > late";

fn started(work: &Path) -> i32 {
    until("the command starts", || work.join("pid").exists());
    let pid = std::fs::read_to_string(work.join("pid")).unwrap();
    pid.trim().parse().unwrap()
}

#[test]
fn both_eras_list_one_tool() {
    let setup = Setup::new("http://127.0.0.1:9");
    let mut old = setup.start(&[], false);
    for (asked, given) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("1999-01-01", "2025-11-25"),
    ] {
        let hello = json!({"protocolVersion":asked,"capabilities":{},"clientInfo":{"name":"t","version":"1"}});
        let result = &old.ask("initialize", hello)["result"];
        assert_eq!(result["protocolVersion"], given);
        assert_eq!(result["serverInfo"]["name"], "harn");
        assert!(result["capabilities"]["tools"].is_object());
        assert!(result.get("resultType").is_none());
    }
    old.write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let list = old.ask("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "harn");
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["prompt"]));
    assert_eq!(old.ask("ping", json!({}))["result"], json!({}));
    // A probe without the new metadata has to fail, or the client would take the wrong era.
    assert_eq!(
        old.ask("server/discover", json!({}))["error"]["code"],
        -32602
    );
    assert!(old.leave().is_empty());

    let mut new = setup.start(&[], true);
    let found = &new.ask("server/discover", json!({}))["result"];
    assert_eq!(found["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(found["resultType"], "complete");
    assert_eq!(found["cacheScope"], "public");
    let list = &new.ask("tools/list", json!({}))["result"];
    assert_eq!(list["tools"].as_array().unwrap(), tools);
    assert_eq!(list["resultType"], "complete");
    assert_eq!(
        list["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "harn"
    );
    new.modern = false;
    let other = json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2031-01-01","io.modelcontextprotocol/clientCapabilities":{}}});
    let error = &new.ask("tools/list", other)["error"];
    assert_eq!(error["code"], -32022);
    assert_eq!(error["data"]["supported"][0], "2026-07-28");
    assert_eq!(error["data"]["requested"], "2031-01-01");
    let partial = json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}});
    assert_eq!(new.ask("tools/list", partial)["error"]["code"], -32602);
}

#[test]
fn garbage_gets_errors_and_the_server_goes_on() {
    let setup = Setup::new("http://127.0.0.1:9");
    let mut client = setup.start(&[], false);
    client.write("");
    for (line, code) in [
        ("not json", -32700),
        ("[]", -32600),
        ("42", -32600),
        (r#"{"jsonrpc":"2.0","id":1}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, -32600),
        (
            r#"{"jsonrpc":"2.0","id":7,"method":"resources/list"}"#,
            -32601,
        ),
        (
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"other"}}"#,
            -32602,
        ),
    ] {
        client.write(line);
        assert_eq!(client.read()["error"]["code"], code, "{line}");
    }
    client
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"\xff\xfe\n")
        .unwrap();
    assert_eq!(client.read()["error"]["code"], -32700);
    client.write(&"x".repeat(17 * 1024 * 1024));
    assert_eq!(client.read()["error"]["code"], -32700);
    client.write(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#);
    client.write(r#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#);
    client.write(r#"{"jsonrpc":"2.0","method":"notifications/unknown"}"#);
    assert_eq!(client.ask("ping", json!({}))["result"], json!({}));

    // Mistakes in the arguments are for the model to read.
    let file = setup.work().join("file");
    std::fs::write(&file, "").unwrap();
    for (arguments, words) in [
        (json!({}), "prompt is required"),
        (json!({"prompt":" "}), "prompt is required"),
        (json!({"prompt":3}), "prompt must be a string"),
        (
            json!({"prompt":"x","cwd":"/no/where"}),
            "cwd is not a directory: /no/where",
        ),
        (
            json!({"prompt":"x","cwd":"file"}),
            "cwd is not a directory: file",
        ),
        (json!({"prompt":"x","session_id":"zzzz"}), "session_id zzzz"),
        (
            json!({"prompt":"x","session_id":file}),
            "invalid session_id",
        ),
        (
            json!({"prompt":"x","max_cost":1}),
            "unknown argument max_cost",
        ),
        (json!({"prompt":"x","max_cost_usd":-1}), "nonnegative"),
        (json!({"prompt":"x","reasoning":"huge"}), "reasoning"),
    ] {
        let result = client.call(arguments.clone());
        assert_eq!(result["isError"], true, "{arguments}");
        let shown = result["content"][0]["text"].as_str().unwrap();
        assert!(shown.contains(words), "{arguments}: {shown}");
        assert_eq!(result["structuredContent"]["success"], false);
    }
    assert!(client.leave().is_empty());
}

#[test]
fn a_run_answers_and_continues_with_progress() {
    let (url, requests) = provider(|request| {
        let last = request["messages"].as_array().unwrap().last().unwrap();
        if prompt(request) == "make a file" && last["content"][0]["type"] != "tool_result" {
            bash("echo made > made")
        } else {
            text(&format!("done: {}", prompt(request)))
        }
    });
    let setup = Setup::new(&url);
    let sub = setup.work().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut client = setup.start(&[], true);
    client.request(
        "tools/call",
        json!({"name":"harn","arguments":{"prompt":"make a file","cwd":"sub"},"_meta":{"progressToken":"p"}}),
    );
    let mut steps = Vec::new();
    let result = loop {
        let message = client.read();
        if message["method"] != "notifications/progress" {
            break message["result"].clone();
        }
        assert_eq!(message["params"]["progressToken"], "p");
        steps.push((
            message["params"]["progress"].as_u64().unwrap(),
            message["params"]["message"].as_str().unwrap().to_owned(),
        ));
    };
    assert!(steps.windows(2).all(|w| w[0].0 < w[1].0), "{steps:?}");
    assert!(steps.iter().any(|(_, text)| text == "Run it"), "{steps:?}");
    assert_eq!(result["isError"], false);
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["content"][0]["text"], "done: make a file");
    let data = &result["structuredContent"];
    assert_eq!(data["answer"], "done: make a file");
    assert_eq!(
        (&data["turns"], &data["success"]),
        (&json!(2), &json!(true))
    );
    // No price is known for this model.
    assert!(data["cost_usd"].is_null());
    assert!(sub.join("made").exists());

    let id = data["session_id"].as_str().unwrap();
    let again = client.call(json!({"prompt":"-m more","session_id":id}));
    assert_eq!(again["content"][0]["text"], "done: -m more");
    assert_eq!(again["structuredContent"]["session_id"], id);
    let sent = requests.lock().unwrap().last().unwrap().to_string();
    assert!(sent.contains("make a file") && sent.contains("-m more"));
    let elsewhere = client.call(json!({"prompt":"x","session_id":id,"cwd":"."}));
    let shown = elsewhere["content"][0]["text"].as_str().unwrap();
    assert!(shown.contains("leave cwd out"), "{shown}");
}

#[test]
fn a_failed_run_is_a_tool_error() {
    let setup = Setup::new("http://127.0.0.1:9");
    let mut command = setup.command();
    command.arg("mcp").env_remove("ANTHROPIC_API_KEY");
    let mut client = setup.start_with(&mut command, false);
    let result = client.call(json!({"prompt":"x"}));
    assert_eq!(result["isError"], true);
    let shown = result["content"][0]["text"].as_str().unwrap();
    assert!(shown.contains("ANTHROPIC_API_KEY"), "{shown}");
    assert_eq!(result["structuredContent"]["answer"], shown);

    // Runs inside runs stop at the depth limit.
    let mut client = setup.start_with(setup.command().arg("mcp").env("HARN_DEPTH", "2"), false);
    let result = client.call(json!({"prompt":"x"}));
    let shown = result["content"][0]["text"].as_str().unwrap();
    assert!(shown.contains("depth limit"), "{shown}");
}

#[test]
fn calls_run_at_the_same_time() {
    // Each answer waits until both requests have arrived.
    let gate = Arc::new(std::sync::Barrier::new(2));
    let (url, _) = provider(move |request| {
        gate.wait();
        text(&prompt(request))
    });
    let setup = Setup::new(&url);
    let mut client = setup.start(&["--no-session"], false);
    let mut wanted = std::collections::HashMap::new();
    for name in ["one", "two"] {
        let id = client.request(
            "tools/call",
            json!({"name":"harn","arguments":{"prompt":name}}),
        );
        wanted.insert(id, name);
    }
    for _ in 0..2 {
        let answer = client.read();
        let name = wanted.remove(&answer["id"].as_u64().unwrap()).unwrap();
        assert_eq!(answer["result"]["content"][0]["text"], name);
        assert!(answer["result"]["structuredContent"]["session_id"].is_null());
    }
    let result = client.call(json!({"prompt":"x","session_id":"abcd"}));
    let shown = result["content"][0]["text"].as_str().unwrap();
    assert!(shown.contains("--no-session"), "{shown}");
}

#[test]
fn cancelled_and_abandoned_runs_leave_no_process() {
    for end in ["cancel", "leave", "kill"] {
        let (url, _) = provider(|_| bash(BLOCK));
        let setup = Setup::new(&url);
        let mut client = setup.start(&[], false);
        let id = client.request(
            "tools/call",
            json!({"name":"harn","arguments":{"prompt":"block"},"_meta":{"progressToken":1}}),
        );
        let pid = started(&setup.work());
        assert!(alive(pid));
        let left = match end {
            "cancel" => {
                client.write(
                    &json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}})
                        .to_string(),
                );
                until("the command stops", || !alive(pid));
                // The cancelled call gets no answer; the next request does.
                let mut left = Vec::new();
                let ping = client.request("ping", json!({}));
                loop {
                    let message = client.read();
                    if message["id"] == ping {
                        break;
                    }
                    left.push(message);
                }
                left.extend(client.leave());
                left
            }
            "leave" => client.leave(),
            _ => {
                client.child.kill().unwrap();
                client.child.wait().unwrap();
                vec![]
            }
        };
        assert!(left.iter().all(|m| m["method"] == "notifications/progress"));
        until("the command stops", || !alive(pid));
        // The transcript is closed properly: the interrupted call has its result.
        let sessions = setup.dir.path().join("harn/sessions");
        let transcript = || {
            let folder = std::fs::read_dir(&sessions).unwrap().next().unwrap();
            let files = std::fs::read_dir(folder.unwrap().path()).unwrap();
            let mut paths = files.map(|f| f.unwrap().path());
            let path = paths.find(|p| p.extension().is_some_and(|e| e == "jsonl"));
            std::fs::read_to_string(path.unwrap()).unwrap()
        };
        until("the transcript ends", || transcript().contains("cancelled"));
        assert!(!setup.work().join("late").exists());
    }
}

#[test]
fn callers_cannot_raise_the_limits_of_the_owner() {
    let (url, requests) = provider(|_| text("answer"));
    let setup = Setup::new(&url);
    let prices = json!({"models":{"anthropic/test":{"input":10000,"output":0}}});
    // Each answer costs one dollar.
    setup.config(json!({"pricing":prices,"max_cost_usd":0.5}));
    let over = |result: &Value| {
        let shown = result["content"][0]["text"].as_str().unwrap();
        result["isError"] == true && shown.contains("cost")
    };
    let mut client = setup.start(&[], false);
    let result = client.call(json!({"prompt":"x","max_cost_usd":100}));
    assert!(over(&result), "config: {result}");
    assert_eq!(result["structuredContent"]["cost_usd"], 1.0);
    let mut client = setup.start(&["--max-cost", "3"], false);
    assert_eq!(client.call(json!({"prompt":"x"}))["isError"], false);
    assert!(over(&client.call(json!({"prompt":"x","max_cost_usd":0.1}))));
    let mut client = setup.start(&["--max-cost", "0.2"], false);
    assert!(over(&client.call(json!({"prompt":"x","max_cost_usd":9}))));

    // With a sandbox, the directory and the model stay within its reach.
    setup.config(json!({}));
    let mut client = setup.start(&["--sandbox"], false);
    let before = requests.lock().unwrap().len();
    let mut refused = |arguments: Value, words: &str| {
        let result = client.call(arguments);
        let shown = result["content"][0]["text"].as_str().unwrap().to_owned();
        assert!(
            result["isError"] == true && shown.contains(words),
            "{shown}"
        );
    };
    refused(json!({"prompt":"x","cwd":".."}), "cwd must be inside");
    refused(json!({"prompt":"x","cwd":"/"}), "cwd must be inside");
    let model = "claude-code/sonnet";
    refused(json!({"prompt":"x","model":model}), "do not obey");
    let elsewhere = setup
        .command()
        .args(["--json", "x"])
        .current_dir(setup.dir.path())
        .output()
        .unwrap();
    let last = String::from_utf8(elsewhere.stdout).unwrap();
    let last: Value = serde_json::from_str(last.lines().last().unwrap()).unwrap();
    let id = &last["data"]["session"];
    refused(json!({"prompt":"x","session_id":id}), "cwd must be inside");
    assert_eq!(requests.lock().unwrap().len(), before + 1);
}

#[cfg(target_os = "macos")]
#[test]
fn the_sandbox_of_the_server_confines_its_runs() {
    let (url, _) = provider(
        |request| match request["messages"].as_array().unwrap().len() {
            1 => bash("echo x > ../../outside; echo y > inside; true"),
            _ => text("answer"),
        },
    );
    // Temporary directories are writable in the sandbox, so work somewhere else.
    let mut setup = Setup::new(&url);
    setup.dir = tempfile::tempdir_in(harn::config::home_dir().unwrap()).unwrap();
    std::fs::create_dir_all(setup.dir.path().join("work/sub")).unwrap();
    let mut client = setup.start(&["--sandbox"], false);
    let result = client.call(json!({"prompt":"escape","cwd":"sub"}));
    assert_eq!(result["isError"], false, "{result}");
    assert!(setup.work().join("sub/inside").exists());
    assert!(!setup.dir.path().join("outside").exists());
}

#[test]
fn refuses_options_of_a_single_run() {
    let setup = Setup::new("http://127.0.0.1:9");
    for flag in ["-q", "-c", "--repl"] {
        let output = setup.command().args(["mcp", flag]).output().unwrap();
        assert!(!output.status.success(), "{flag}");
        assert!(output.stdout.is_empty());
    }
}
