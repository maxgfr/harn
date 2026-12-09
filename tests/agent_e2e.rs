use harn::{
    agent::{Agent, AgentEvent},
    message::{Block, Role},
    provider::{Event, ModelRef, Provider, anthropic::Anthropic, openai_chat::OpenAiChat},
    tools::default_tools,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn server(responses: Vec<Vec<Value>>) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for response in responses {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse::<usize>().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            requests.push(serde_json::from_slice(&body).unwrap());
            let mut sse = String::new();
            for value in response {
                if value == "[DONE]" {
                    sse.push_str("data: [DONE]\n\n");
                } else {
                    sse.push_str(&format!("data: {value}\n\n"));
                }
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}", sse.len()).unwrap();
        }
        requests
    });
    (base_url, handle)
}

fn run_agent(provider: Box<dyn Provider>, model: ModelRef) -> Vec<harn::message::Message> {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = Agent::new(provider, model, default_tools(), dir.path().into());
    agent.system = "Test prompt".into();
    let mut text = String::new();
    let mut turns = 0;
    agent
        .prompt("Write the file and say done.", &mut |e| match e {
            AgentEvent::Provider(Event::TextDelta(delta)) => text.push_str(&delta),
            AgentEvent::TurnEnd { .. } => turns += 1,
            _ => {}
        })
        .unwrap();
    assert_eq!(text, "done");
    assert_eq!(turns, 2);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("hello.txt")).unwrap(),
        "hello"
    );
    assert_eq!(agent.messages.last().unwrap().role, Role::Assistant);
    assert_eq!(
        agent.messages.last().unwrap().content,
        vec![Block::Text {
            text: "done".into()
        }]
    );
    agent.messages
}

#[test]
fn anthropic_tool_roundtrip() {
    let (url, handle) = server(vec![
        vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":100,"cache_read_input_tokens":50,"cache_creation_input_tokens":20,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"consider"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call_1","name":"write","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"hello.txt\","}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"content\":\"hello\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":20}}),
            json!({"type":"message_stop"}),
        ],
        vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":110,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}),
            json!({"type":"message_stop"}),
        ],
    ]);
    let model: ModelRef = "anthropic/test".parse().unwrap();
    let messages = run_agent(
        Box::new(Anthropic::new(model.clone(), url, "test-key")),
        model,
    );
    let usage = messages[1].usage.unwrap();
    assert_eq!(
        (
            usage.input,
            usage.output,
            usage.cache_read,
            usage.cache_write
        ),
        (100, 20, 50, 20)
    );
    let requests = handle.join().unwrap();
    assert_eq!(
        requests[0]["system"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(
        requests[0]["messages"][0]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(requests[1]["messages"][1]["content"][0]["signature"], "sig");
    assert_eq!(
        requests[1]["messages"][2]["content"][0]["tool_use_id"],
        "call_1"
    );
    assert_eq!(
        requests[1]["messages"][2]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn openai_tool_roundtrip() {
    let (url, handle) = server(vec![
        vec![
            json!({"choices":[{"delta":{"reasoning_content":"think"}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"write","arguments":"{\"path\":\"hello.txt\","}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hello\"}"}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":30}}}),
            json!("[DONE]"),
        ],
        vec![
            json!({"choices":[{"delta":{"content":"do"}}]}),
            json!({"choices":[{"delta":{"content":"ne"},"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
    ]);
    let model: ModelRef = "openai/test".parse().unwrap();
    let messages = run_agent(Box::new(OpenAiChat::new(model.clone(), url, None)), model);
    let usage = messages[1].usage.unwrap();
    assert_eq!((usage.input, usage.output, usage.cache_read), (70, 20, 30));
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["stream_options"]["include_usage"], true);
    assert_eq!(requests[1]["messages"][2]["reasoning_content"], "think");
    assert_eq!(requests[1]["messages"][3]["role"], "tool");
    assert_eq!(requests[1]["messages"][3]["tool_call_id"], "call_1");
}

#[test]
fn responses_tool_and_reasoning_roundtrip() {
    use harn::provider::openai_responses::OpenAiResponses;
    let reasoning = json!({"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"think"}],"encrypted_content":"opaque-ciphertext"});
    let (url, handle) = server(vec![
        vec![
            json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[]}}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":0,"delta":"think"}),
            json!({"type":"response.output_item.done","output_index":0,"item":reasoning}),
            json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"write","arguments":""}}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"path\":\"hello.txt\","}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"\"content\":\"hello\"}"}),
            json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"write"}}),
            json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":20,"input_tokens_details":{"cached_tokens":30}}}}),
        ],
        vec![
            json!({"type":"response.output_text.delta","output_index":0,"delta":"do"}),
            json!({"type":"response.output_text.delta","output_index":0,"delta":"ne"}),
            json!({"type":"response.completed","response":{"usage":{"input_tokens":120,"output_tokens":2}}}),
        ],
    ]);
    let model: ModelRef = "openai/test".parse().unwrap();
    let messages = run_agent(
        Box::new(OpenAiResponses::new(model.clone(), url, None)),
        model,
    );
    assert_eq!(messages[1].usage.unwrap().cache_read, 30);
    assert_eq!(messages[1].usage.unwrap().input, 70);
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["instructions"], "Test prompt");
    assert_eq!(requests[0]["tools"][0]["type"], "function");
    assert_eq!(requests[0]["max_output_tokens"], 8192);
    assert_eq!(
        requests[0]["include"],
        json!(["reasoning.encrypted_content"])
    );
    assert!(
        requests[0]["prompt_cache_key"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(
        requests[0]["prompt_cache_key"],
        requests[1]["prompt_cache_key"]
    );
    let items = requests[1]["input"].as_array().unwrap();
    assert_eq!(items[1]["encrypted_content"], "opaque-ciphertext");
    assert_eq!(items[1]["summary"], reasoning["summary"]);
    assert!(items[1].get("id").is_none());
    assert_eq!(items[2]["call_id"], "call_1");
    assert_eq!(items[3]["type"], "function_call_output");
    assert_eq!(items[3]["call_id"], "call_1");
}

fn text_response(text: &str) -> Vec<Value> {
    vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}),
        json!({"type":"message_stop"}),
    ]
}

fn cli(dir: &tempfile::TempDir, url: &str) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_harn"));
    command
        .env("HARN_HOME", dir.path().join("harn"))
        .env("ANTHROPIC_BASE_URL", url)
        .env("ANTHROPIC_API_KEY", "fixture-key")
        .env("HARN_MODEL", "anthropic/test")
        .env_remove("HARN_FORCE_REPL")
        .env_remove("HARN_REASONING")
        .current_dir(dir.path())
        .stdin(std::process::Stdio::null());
    command
}

fn json_events(output: std::process::Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        lines
            .iter()
            .all(|line| line.get("type").is_some() && line.get("data").is_some())
    );
    assert_eq!(lines.last().unwrap()["type"], "result");
    assert_eq!(lines.last().unwrap()["data"]["is_error"], false);
    lines
}

#[test]
fn json_continue_and_resume_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        text_response("first answer"),
        text_response("second answer"),
        text_response("third answer"),
    ]);
    let first = json_events(
        cli(&dir, &url)
            .args(["--json", "first prompt"])
            .output()
            .unwrap(),
    );
    let result = &first.last().unwrap()["data"];
    assert_eq!(result["text"], "first answer");
    assert_eq!(result["usage"]["input"], 100);
    assert_eq!(result["usage"]["output"], 2);
    let id = result["session"].as_str().unwrap();
    assert_eq!(id.len(), 8);
    let second = json_events(
        cli(&dir, &url)
            .args(["--json", "--continue", "second prompt"])
            .output()
            .unwrap(),
    );
    assert_eq!(second.last().unwrap()["data"]["session"], id);
    let third = json_events(
        cli(&dir, &url)
            .args(["--json", "--resume", &id[..5], "third prompt"])
            .output()
            .unwrap(),
    );
    assert_eq!(third.last().unwrap()["data"]["session"], id);
    let requests = handle.join().unwrap();
    assert_eq!(
        requests[1]["messages"][0]["content"][0]["text"],
        "first prompt"
    );
    assert_eq!(
        requests[1]["messages"][1]["content"][0]["text"],
        "first answer"
    );
    assert_eq!(
        requests[1]["messages"][2]["content"][0]["text"],
        "second prompt"
    );
    assert_eq!(
        requests[2]["messages"][3]["content"][0]["text"],
        "second answer"
    );
    let output = cli(&dir, &url).arg("sessions").output().unwrap();
    assert!(output.status.success());
    let list = String::from_utf8(output.stdout).unwrap();
    assert!(list.contains(id) && list.contains("anthropic/test") && list.contains("first prompt"));
}

#[test]
fn repl_compaction_alias_and_no_session() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        text_response("answer"),
        text_response("handoff"),
        text_response("after"),
    ]);
    std::fs::create_dir(dir.path().join("harn")).unwrap();
    std::fs::write(
        dir.path().join("harn/config.json"),
        r#"{"aliases":{"other":"anthropic/other"},"default_model":"anthropic/ignored"}"#,
    )
    .unwrap();
    let mut child = cli(&dir, &url)
        .args(["--repl", "--no-session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"/help\nfirst \\\nline\n/compact focus\n/model other\nnext\n/quit\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "answer\nhandoff\nafter\n"
    );
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("/compact")
    );
    assert!(!dir.path().join("harn/sessions").exists());
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["model"], "test");
    assert_eq!(
        requests[0]["messages"][0]["content"][0]["text"],
        "first \nline"
    );
    assert!(requests[1].get("tools").is_none());
    assert!(
        requests[1]["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("focus")
    );
    assert_eq!(requests[2]["model"], "other");
    assert_eq!(
        requests[2]["messages"][0]["content"][0]["text"],
        "[harn] Summary of earlier conversation:\nhandoff"
    );
}

#[test]
fn retry_after_partial_output_persists_only_success() {
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![
        vec![
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"discarded"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"abandoned","name":"write","input":{"path":"never","content":"test"}}}),
            json!({"type":"error","error":{"type":"overloaded_error"}}),
        ],
        text_response("accepted"),
    ]);
    let output = cli(&dir, &url).args(["--json", "hello"]).output().unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("[harn] retrying…"));
    let events = json_events(output);
    assert_eq!(events.iter().filter(|e| e["type"] == "retry").count(), 1);
    assert_eq!(events.last().unwrap()["data"]["text"], "accepted");
    assert!(!dir.path().join("never").exists());
    let root = dir.path().join("harn/sessions");
    let folder = std::fs::read_dir(root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let path = std::fs::read_dir(folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let transcript = std::fs::read_to_string(path).unwrap();
    assert!(!transcript.contains("discarded") && !transcript.contains("abandoned"));
    assert_eq!(transcript.matches("accepted").count(), 1);
    let requests = handle.join().unwrap();
    assert_eq!(requests[0], requests[1]);
}

#[test]
fn reasoning_precedence_and_repl_updates() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("ok"); 8]);
    let home = dir.path().join("harn");
    std::fs::create_dir(&home).unwrap();
    let config = home.join("config.json");
    let run = |env: Option<&str>, level: Option<&str>| {
        let mut cmd = cli(&dir, &url);
        if let Some(env) = env {
            cmd.env("HARN_REASONING", env);
        }
        if let Some(level) = level {
            cmd.args(["--reasoning", level]);
        }
        json_events(
            cmd.args(["--json", "--no-session", "hello"])
                .output()
                .unwrap(),
        );
    };
    run(None, None);
    std::fs::write(&config, r#"{"reasoning":"low"}"#).unwrap();
    run(None, None);
    run(Some("medium"), None);
    run(Some("medium"), Some("xhigh"));
    let mut child = cli(&dir, &url)
        .args(["--repl", "--no-session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(
        b"/reasoning high\nfirst\n/reasoning medium\n/compact\n/reasoning invalid\nsecond\n/model anthropic/other\n/reasoning none\n/new\nthird\n/quit\n",
    ).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("reasoning must be one of"));
    let requests = handle.join().unwrap();
    let budgets = [
        None,
        Some(2048),
        Some(8192),
        Some(48000),
        Some(24576),
        Some(8192),
        Some(8192),
        None,
    ];
    for (request, budget) in requests.iter().zip(budgets) {
        if let Some(budget) = budget {
            assert_eq!(
                request["thinking"],
                json!({"type":"enabled","budget_tokens":budget})
            );
            assert_eq!(request["max_tokens"], budget + 8192);
        } else {
            assert!(request.get("thinking").is_none());
            assert_eq!(request["max_tokens"], 8192);
        }
    }
    assert_eq!(requests[7]["model"], "other");
}

#[test]
fn streamed_text_precedes_status_with_exactly_one_newline() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    let (url, handle) = server(vec![text_response("ok"), text_response("ok\n")]);
    let path = dir.path().join("combined.txt");
    for _ in 0..2 {
        let file = std::fs::File::create(&path).unwrap();
        let status = cli(&dir, &url)
            .args(["--no-session", "hello"])
            .stdout(Stdio::from(file.try_clone().unwrap()))
            .stderr(Stdio::from(file))
            .status()
            .unwrap();
        assert!(status.success());
        let combined = std::fs::read_to_string(&path).unwrap();
        assert!(combined.starts_with("ok\nturn 1 ·"), "{combined:?}");
        assert_eq!(combined.lines().count(), 2);
    }
    handle.join().unwrap();
}
