//! `harn mcp`: a Model Context Protocol server on stdin and stdout with one tool.
//! Each call runs this binary as a child process, so that calls are isolated and parallel.
//! It serves clients of both eras: the `initialize` handshake (2025-11-25 and earlier) and
//! per-request metadata with `server/discover` (2026-07-28).
use super::{
    SandboxMode,
    args::{Options, Result},
    doctor,
    signals::Signals,
};
use harn::{config::Config, session::Session};
use nix::{
    sys::signal::{Signal, kill, killpg},
    unistd::{Pid, getppid},
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, IsTerminal, Read, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const META: &str = "io.modelcontextprotocol";
const ARGUMENTS: [&str; 6] = [
    "prompt",
    "cwd",
    "model",
    "reasoning",
    "session_id",
    "max_cost_usd",
];
/// Runs at the same time; more calls wait, up to a limit.
const RUNNING: usize = 4;
const PENDING: usize = 32;
/// Longest message from the client.
const MESSAGE: u64 = 16 * 1024 * 1024;
/// Longest silence towards a client that asked for progress.
const BEAT: Duration = Duration::from_secs(10);
/// Time a cancelled run gets to stop its command and close its transcript.
const GRACE: Duration = Duration::from_secs(8);
/// Process that has to stay alive for a run to go on.
const PARENT: &str = "HARN_PARENT";

/// What a running call hears about.
enum News {
    Event(Value),
    Ended,
    Cancel,
}

struct Server {
    opts: Options,
    depth: usize,
    /// Calls that still owe an answer, by request ID.
    calls: Mutex<HashMap<String, Sender<News>>>,
    running: AtomicUsize,
}

/// A run's outcome for the caller.
struct Outcome {
    answer: String,
    session: Value,
    cost: Value,
    turns: u64,
    success: bool,
}

impl Outcome {
    fn failure(message: String) -> Self {
        Self {
            answer: message,
            session: Value::Null,
            cost: Value::Null,
            turns: 0,
            success: false,
        }
    }

    /// Some clients show the model the text, others only the structured content.
    fn result(&self) -> Value {
        json!({
            "content": [{"type": "text", "text": self.answer}],
            "structuredContent": {
                "answer": self.answer,
                "session_id": self.session,
                "cost_usd": self.cost,
                "turns": self.turns,
                "success": self.success,
            },
            "isError": !self.success,
        })
    }
}

fn tool() -> Value {
    let text = |about: &str| json!({"type": "string", "description": about});
    json!({
        "name": "harn",
        "description": "Hand a self-contained coding task, review or question to harn, a separate coding agent that can run another model. It works in a directory on its own and returns its final answer. It does not see this conversation: put the goal, the files, the constraints and how to verify in the prompt.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": text("The complete task."),
                "cwd": text("Directory to work in. Default: where this server was started."),
                "model": text("PROVIDER/MODEL, such as chatgpt/gpt-6.2-sol, claude-code/sonnet or ollama/NAME. Default: the one set up in harn."),
                "reasoning": {
                    "type": "string",
                    "enum": ["none", "minimal", "low", "medium", "high", "xhigh", "max"],
                },
                "session_id": text("Continue the run that returned this ID."),
                "max_cost_usd": {
                    "type": "number",
                    "minimum": 0,
                    "description": "Stop once the session has cost this much. The server's own limit still applies.",
                },
            },
            "required": ["prompt"],
            "additionalProperties": false,
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "answer": {"type": "string"},
                "session_id": {"type": ["string", "null"]},
                "cost_usd": {"type": ["number", "null"], "description": "Null when unknown."},
                "turns": {"type": "integer"},
                "success": {"type": "boolean"},
            },
            "required": ["answer", "session_id", "cost_usd", "turns", "success"],
        },
    })
}

/// Serve until the client closes stdin.
pub(super) fn serve(opts: Options, depth: usize) -> Result<()> {
    if opts.json || opts.quiet || opts.repl || opts.latest || opts.resume.is_some() {
        return Err("harn mcp takes no --json, --quiet, --repl, --continue or --resume".into());
    }
    if io::stdin().is_terminal() {
        eprintln!(
            "harn mcp speaks the Model Context Protocol on stdin and stdout; an MCP client starts it (Ctrl-D ends)."
        );
    }
    let server = Server {
        opts,
        depth,
        calls: Mutex::default(),
        running: AtomicUsize::new(0),
    };
    let mut input = io::stdin().lock();
    thread::scope(|scope| {
        let result = loop {
            match read_message(&mut input) {
                Ok(None) => break Ok(()),
                Ok(Some(line)) => server.receive(&line, scope),
                Err(e) => break Err(e.into()),
            }
        };
        // Nobody is left to read the answers. Leaving the scope waits for the runs to stop.
        for (_, call) in server.calls().drain() {
            let _ = call.send(News::Cancel);
        }
        result
    })
}

/// One line, or an empty one instead of a line that is too long.
fn read_message(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut size = 0;
    loop {
        let mut part = Vec::new();
        let read = input.by_ref().take(MESSAGE).read_until(b'\n', &mut part)?;
        size += read as u64;
        let end = part.last() == Some(&b'\n') || read == 0;
        if size <= MESSAGE {
            line = part;
        }
        if end {
            return Ok(match size {
                0 => None,
                1..=MESSAGE => Some(line),
                _ => Some(b"message too long".to_vec()),
            });
        }
    }
}

fn send(message: Value) {
    // A client that is gone also closes stdin, which ends the server.
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

fn error(id: &Value, code: i64, message: &str, data: Option<Value>) {
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
}

fn identity() -> Value {
    json!({"name": "harn", "version": harn::VERSION})
}

/// A result in the shape of the client's era. `cached` marks what never changes.
fn respond(id: &Value, mut result: Value, modern: bool, cached: bool) {
    if modern {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({format!("{META}/serverInfo"): identity()});
        if cached {
            result["ttlMs"] = 3_600_000.into();
            result["cacheScope"] = "public".into();
        }
    }
    send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

impl Server {
    fn calls(&self) -> MutexGuard<'_, HashMap<String, Sender<News>>> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn receive<'scope, 'env>(
        &'scope self,
        line: &[u8],
        scope: &'scope thread::Scope<'scope, 'env>,
    ) {
        if line.trim_ascii().is_empty() {
            return;
        }
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            return error(&Value::Null, -32700, "Parse error", None);
        };
        let (method, id) = (message["method"].as_str(), message.get("id"));
        let params = &message["params"];
        let Some(method) = method else {
            // Answers to requests this server never sends.
            if message.get("result").is_none() && message.get("error").is_none() {
                error(&Value::Null, -32600, "Invalid request", None);
            }
            return;
        };
        let Some(id) = id else {
            if method == "notifications/cancelled"
                && let Some(call) = self.calls().remove(&params["requestId"].to_string())
            {
                let _ = call.send(News::Cancel);
            }
            return;
        };
        if !id.is_string() && !id.is_number() {
            return error(&Value::Null, -32600, "Invalid request ID", None);
        }
        let meta = &params["_meta"];
        let version = meta.get(format!("{META}/protocolVersion"));
        let modern = version.is_some_and(|v| v == MODERN);
        if let Some(version) = version
            && !modern
            && !LEGACY.iter().any(|v| version == v)
        {
            let supported: Vec<_> = [MODERN].into_iter().chain(LEGACY).collect();
            let data = json!({"supported": supported, "requested": version});
            return error(id, -32022, "Unsupported protocol version", Some(data));
        }
        if (modern || method == "server/discover")
            && !(version.is_some() && meta[format!("{META}/clientCapabilities")].is_object())
        {
            let message = "Missing protocol version or client capabilities in _meta";
            return error(id, -32602, message, None);
        }
        match method {
            "initialize" => {
                let asked = &params["protocolVersion"];
                let version = LEGACY.iter().find(|v| asked == **v).unwrap_or(&LEGACY[0]);
                let result = json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": identity(),
                });
                respond(id, result, false, false);
            }
            "server/discover" => {
                let result = json!({
                    "supportedVersions": [MODERN],
                    "capabilities": {"tools": {}},
                });
                respond(id, result, true, true);
            }
            "ping" => respond(id, json!({}), modern, false),
            "tools/list" => respond(id, json!({"tools": [tool()]}), modern, true),
            "tools/call" if params["name"] != "harn" => {
                error(
                    id,
                    -32602,
                    &format!("Unknown tool: {}", params["name"]),
                    None,
                );
            }
            "tools/call" => {
                let key = id.to_string();
                let (tell, news) = channel();
                {
                    let mut calls = self.calls();
                    if calls.contains_key(&key) {
                        return error(id, -32600, "Request ID already in use", None);
                    }
                    if calls.len() >= PENDING {
                        let busy = Outcome::failure(format!("{PENDING} calls are pending already"));
                        return respond(id, busy.result(), modern, false);
                    }
                    calls.insert(key.clone(), tell.clone());
                }
                let (id, params) = (id.clone(), params.clone());
                scope.spawn(move || {
                    let mut progress = Progress {
                        server: self,
                        key: &key,
                        token: params["_meta"].get("progressToken").cloned(),
                        count: 0,
                        last: Instant::now(),
                    };
                    let outcome = self
                        .command(&params["arguments"])
                        .and_then(|(command, prompt)| {
                            self.run(command, prompt, (tell, news), &mut progress)
                        })
                        .unwrap_or_else(Outcome::failure);
                    // A cancelled call is gone from the list and gets no answer.
                    let mut calls = self.calls();
                    if calls.remove(&key).is_some() {
                        respond(&id, outcome.result(), modern, false);
                    }
                });
            }
            _ => error(id, -32601, &format!("Method not found: {method}"), None),
        }
    }

    /// The child process for a call and its prompt, within the limits of the owner.
    fn command(&self, args: &Value) -> std::result::Result<(Command, String), String> {
        let none = Map::new();
        let args = match args {
            Value::Object(args) => args,
            Value::Null => &none,
            _ => return Err("arguments must be an object".into()),
        };
        if let Some(name) = args.keys().find(|k| !ARGUMENTS.contains(&k.as_str())) {
            let known = ARGUMENTS.join(", ");
            return Err(format!("unknown argument {name}; harn accepts {known}"));
        }
        let text = |name: &str| match args.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.as_str())),
            Some(_) => Err(format!("{name} must be a string")),
        };
        let prompt = text("prompt")?
            .filter(|p| !p.trim().is_empty())
            .ok_or("prompt is required: describe the complete task")?;
        let opts = &self.opts;
        // Read again for each call: the owner may have changed it.
        let config = Config::load().map_err(|e| e.to_string())?;
        let confined = SandboxMode::resolve(opts, &config).map_err(|e| e.to_string())?;
        let confined = confined != SandboxMode::Off;

        let mut cwd = opts.cwd.clone();
        if let Some(dir) = text("cwd")? {
            let path = match (dir.strip_prefix("~/"), harn::config::home_dir()) {
                (Some(rest), Ok(home)) => home.join(rest),
                _ => opts.cwd.join(dir),
            };
            cwd = path
                .canonicalize()
                .ok()
                .filter(|path| path.is_dir())
                .ok_or(format!("cwd is not a directory: {dir}"))?;
        }
        let mut model = text("model")?.map(str::to_owned);
        let mut resumed = None;
        if let Some(id) = text("session_id")? {
            if opts.no_session {
                return Err("this server keeps no sessions to continue (--no-session)".into());
            }
            // An ID only: harn itself also accepts the path of a transcript.
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
            if id.is_empty() || !id.chars().all(plain) {
                return Err(format!("invalid session_id: {id}"));
            }
            let session = Session::open(id).map_err(|e| format!("session_id {id}: {e}"))?;
            let folder = &session.header.cwd;
            let place = folder.canonicalize().map_err(|e| {
                let folder = folder.display();
                format!("session {id} works in {folder}, which cannot be opened: {e}")
            })?;
            if text("cwd")?.is_some() && place != cwd {
                let place = place.display();
                return Err(format!("session {id} works in {place}; leave cwd out"));
            }
            cwd = place;
            let used = session.load().map_err(|e| e.to_string())?.2;
            resumed = Some((id, used));
        }
        if confined {
            // The sandbox lets a run write in its directory, and only native tools obey it.
            if !cwd.starts_with(&opts.cwd) {
                let root = opts.cwd.display();
                return Err(format!(
                    "this server runs with a sandbox: cwd must be inside {root}"
                ));
            }
            let resolve = |name: &str| config.resolve_model(name).map_err(|e| e.to_string());
            let asked = match (&model, &resumed) {
                (Some(name), _) => Some(resolve(name)?),
                (None, Some((_, used))) => Some(used.clone()),
                (None, None) => None,
            };
            if asked.is_some_and(|m| m.provider == "claude-code") {
                let own = match &opts.model {
                    Some(name) => name.clone(),
                    None => doctor::default_model(&config),
                };
                if resolve(&own)?.provider != "claude-code" {
                    return Err("this server runs with a sandbox, which claude-code models do not obey; choose another model".into());
                }
            }
        }
        // A continued session keeps its model unless the caller names one.
        if model.is_none() && resumed.is_none() {
            model = opts.model.clone();
        }
        let asked = match args.get("max_cost_usd") {
            None | Some(Value::Null) => None,
            Some(limit) => Some(
                limit
                    .as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .ok_or("max_cost_usd must be a nonnegative number")?,
            ),
        };
        let own = opts.max_cost.or(config.max_cost_usd);
        let limit = asked.into_iter().chain(own).reduce(f64::min);
        let reasoning = text("reasoning")?;
        if let Some(level) = reasoning {
            harn::config::validate_reasoning(level).map_err(|e| e.to_string())?;
        }

        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut command = Command::new(exe);
        command.arg("--json").arg("--cwd").arg(&cwd);
        let mut set = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                command.arg(format!("--{name}={value}"));
            }
        };
        set("resume", resumed.map(|(id, _)| id.to_owned()));
        set("model", model);
        set(
            "reasoning",
            reasoning.map(str::to_owned).or(opts.reasoning.clone()),
        );
        set("max-cost", limit.map(|n| n.to_string()));
        let turns = opts.max_turns_set.then(|| opts.max_turns.to_string());
        set("max-turns", turns);
        set("max-tokens", opts.max_tokens.map(|n| n.to_string()));
        set("sandbox", opts.sandbox.clone());
        set("tools", opts.tools.clone());
        let mode = |freehand| if freehand { "freehand" } else { "tools" };
        set("mode", opts.mode.map(|m| mode(m).to_owned()));
        set("account", opts.account.clone());
        set("claude-permission-mode", opts.permission_mode.clone());
        for (flag, on) in [
            ("--no-network", opts.no_network),
            ("--no-session", opts.no_session),
            ("--claude-strip-api-key", opts.strip_api_key),
        ] {
            if on {
                command.arg(flag);
            }
        }
        command
            .env("HARN_DEPTH", (self.depth + 1).to_string())
            .env(PARENT, std::process::id().to_string())
            .env_remove("HARN_FORCE_REPL");
        Ok((command, prompt.to_owned()))
    }

    /// Take one of the `RUNNING` places.
    fn take_place(&self) -> bool {
        let now = self.running.load(Ordering::SeqCst);
        now < RUNNING
            && self
                .running
                .compare_exchange(now, now + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
    }

    fn run(
        &self,
        mut command: Command,
        prompt: String,
        (tell, news): (Sender<News>, Receiver<News>),
        progress: &mut Progress,
    ) -> std::result::Result<Outcome, String> {
        let cancelled = || Outcome::failure("cancelled".into());
        // Wait for a free place, unless the caller gives up.
        while !self.take_place() {
            match news.recv_timeout(Duration::from_millis(100)) {
                Err(RecvTimeoutError::Timeout) => progress.beat("waiting for other runs"),
                _ => return Ok(cancelled()),
            }
        }
        let _place = Place(&self.running);
        let mut child = command
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start harn: {e}"))?;
        progress.send("started");
        let (mut stdin, stdout) = (child.stdin.take(), child.stdout.take());
        thread::spawn(move || {
            // The prompt goes through stdin: there it is never taken for an option.
            // A run that stopped early closes it.
            if let Some(mut stdin) = stdin.take() {
                let _ = stdin.write_all(prompt.as_bytes());
            }
            for line in stdout
                .map(|out| BufReader::new(out).split(b'\n'))
                .into_iter()
                .flatten()
                .map_while(io::Result::ok)
                .filter(|line| !line.starts_with(br#"{"type":"provider""#))
            {
                if let Ok(event) = serde_json::from_slice(&line) {
                    let _ = tell.send(News::Event(event));
                }
            }
            let _ = tell.send(News::Ended);
        });

        let (mut turns, mut problem, mut result) = (0, None, None);
        let mut asked_to_stop: Option<Instant> = None;
        loop {
            let wait = match asked_to_stop {
                Some(_) => Duration::from_millis(300),
                None => BEAT,
            };
            match news.recv_timeout(wait) {
                Ok(News::Event(event)) => match event["type"].as_str() {
                    Some("tool_start") => {
                        let args = &event["data"]["args"];
                        let about = args["description"].as_str().or(args["path"].as_str());
                        progress.send(about.unwrap_or("running a tool"));
                    }
                    Some("turn_end") => {
                        turns += 1;
                        progress.send(&format!("turn {turns} done"));
                    }
                    Some("error") => problem = event["data"].as_str().map(str::to_owned),
                    Some("result") => result = Some(event["data"].clone()),
                    _ => {}
                },
                Ok(News::Cancel) => {
                    asked_to_stop = Some(Instant::now());
                    interrupt(&child);
                }
                Ok(News::Ended) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => match asked_to_stop {
                    None => progress.beat("still working"),
                    Some(since) if since.elapsed() > GRACE => {
                        let _ = killpg(pid(&child), Signal::SIGKILL);
                        break;
                    }
                    // An interrupt before the turn began would be lost.
                    Some(_) => interrupt(&child),
                },
            }
        }
        let status = stop(&mut child);
        let Some(result) = result else {
            let problem = problem.unwrap_or(format!("harn stopped without a result ({status})"));
            return Err(problem);
        };
        let success = result["is_error"] == false;
        let mut answer = result["text"].as_str().unwrap_or_default().to_owned();
        if !success {
            let problem = problem.unwrap_or("the run failed".into());
            answer = match answer.trim() {
                "" => problem,
                partial => format!("{partial}\n\n[harn] {problem}"),
            };
        } else if answer.trim().is_empty() {
            answer = "(harn finished without an answer)".into();
        }
        Ok(Outcome {
            answer,
            session: result["session"].clone(),
            cost: result["cost_usd"].clone(),
            turns,
            success,
        })
    }
}

/// A place among the running calls.
struct Place<'a>(&'a AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Progress for a client that gave a token: it would cut a silent call short.
struct Progress<'a> {
    server: &'a Server,
    key: &'a str,
    token: Option<Value>,
    count: u64,
    last: Instant,
}

impl Progress<'_> {
    fn send(&mut self, message: &str) {
        self.last = Instant::now();
        let Some(token) = &self.token else { return };
        // Nothing may follow a cancellation.
        let calls = self.server.calls();
        if calls.contains_key(self.key) {
            self.count += 1;
            send(json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": {"progressToken": token, "progress": self.count, "message": message},
            }));
        }
    }

    fn beat(&mut self, message: &str) {
        if self.last.elapsed() >= BEAT {
            self.send(message);
        }
    }
}

fn pid(child: &Child) -> Pid {
    Pid::from_raw(child.id() as i32)
}

/// Like Ctrl-C: the run stops its command and closes its transcript.
fn interrupt(child: &Child) {
    let _ = kill(pid(child), Signal::SIGINT);
}

/// Wait for a run that is ending, and end it when it does not.
fn stop(child: &mut Child) -> String {
    let start = Instant::now();
    while start.elapsed() < GRACE {
        match child.try_wait() {
            Ok(Some(status)) => return status.to_string(),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(e) => return e.to_string(),
        }
    }
    let _ = killpg(pid(child), Signal::SIGKILL);
    child.wait().map_or("unknown".into(), |s| s.to_string())
}

/// A run started by `harn mcp` stops when that server dies without a word, also before
/// it began.
pub(super) fn follow_parent(signals: &Arc<Signals>) -> Result<()> {
    let parent = std::env::var(PARENT).ok().and_then(|p| p.parse().ok());
    let Some(parent) = parent.map(Pid::from_raw) else {
        return Ok(());
    };
    if parent != getppid() {
        return Err("the harn mcp server that started this run is gone".into());
    }
    let cancel = signals.cancel.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(300));
            if getppid() != parent {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    });
    Ok(())
}
