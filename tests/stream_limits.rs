use harn::{
    message::{Block, StopReason},
    provider::{
        Event, Provider, Request, anthropic::Anthropic, openai_chat::OpenAiChat,
        openai_responses::OpenAiResponses,
    },
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
#[path = "support/sse.rs"]
mod mock;

fn request() -> Request {
    Request {
        system: String::new(),
        session_id: String::new(),
        messages: vec![],
        tools: vec![],
        max_tokens: 1024,
        reasoning: None,
    }
}

#[test]
fn refusals_and_terminal_reasons() {
    let (url, server) = mock::server(vec![
        vec![
            json!({"type":"response.refusal.delta","delta":"declined"}),
            json!({"type":"response.completed","response":{"output":[{"type":"message","phase":"final_answer","content":[{"type":"refusal","refusal":"declined"}]}]}}),
        ],
        vec![
            json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"content_filter"}}}),
        ],
        vec![
            json!({"choices":[{"delta":{"refusal":"declined"},"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
        vec![json!({"choices":[{"finish_reason":"content_filter"}]})],
        vec![
            json!({"type":"message_delta","delta":{"stop_reason":"refusal","stop_details":{"category":"policy","explanation":"fixture explanation"}}}),
        ],
        vec![
            json!({"type":"message_delta","delta":{"stop_reason":"model_context_window_exceeded"}}),
        ],
    ]);
    let responses = OpenAiResponses::new("openai/a".parse().unwrap(), &url, None);
    let chat = OpenAiChat::new("openrouter/a".parse().unwrap(), &url, None);
    let anthropic = Anthropic::new("anthropic/a".parse().unwrap(), &url, "");
    let run = |provider: &dyn Provider| {
        let mut displayed = String::new();
        let reply = provider.stream(
            &request(),
            &mut |e| {
                if let Event::TextDelta(s) = e {
                    displayed.push_str(s)
                }
            },
            &AtomicBool::new(false),
        );
        (reply, displayed)
    };
    let (reply, text) = run(&responses);
    assert_eq!(text, "declined");
    let reply = reply.unwrap();
    assert_eq!(reply.replay.unwrap().phases[&0], "final_answer");
    assert!(matches!(&reply.content[0],Block::Text{text} if text=="declined"));
    assert!(
        run(&responses)
            .0
            .unwrap_err()
            .to_string()
            .contains("content_filter")
    );
    let (reply, text) = run(&chat);
    assert_eq!(text, "declined");
    assert_eq!(reply.unwrap().stop_reason, Some(StopReason::Stop));
    assert!(
        run(&chat)
            .0
            .unwrap_err()
            .to_string()
            .contains("content_filter")
    );
    let err = run(&anthropic).0.unwrap_err().to_string();
    assert!(err.contains("policy") && err.contains("fixture explanation"));
    assert!(
        run(&anthropic)
            .0
            .unwrap_err()
            .to_string()
            .contains("context_window_exceeded")
    );
    server.join().unwrap();
}

#[test]
fn indexed_details_replay_on_the_original_model() {
    let details = json!({"index":1,"type":"reasoning.text","id":"r","format":"test","text":"ab","signature":"sig"});
    let encrypted = json!({"index":0,"type":"reasoning.encrypted","data":"opaque"});
    let (url, server) = mock::server(vec![
        vec![
            json!({"choices":[{"delta":{"reasoning_details":[{"index":1,"type":"reasoning.text","id":"r","format":"test","text":"a"},encrypted]}}]}),
            json!({"choices":[{"delta":{"reasoning_details":[{"index":1,"type":"reasoning.text","text":"b","signature":"sig"}]},"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
        vec![
            json!({"choices":[{"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
        vec![
            json!({"choices":[{"finish_reason":"stop"}]}),
            json!("[DONE]"),
        ],
    ]);
    let provider = |name: &str| OpenAiChat::new(name.parse().unwrap(), &url, None);
    let mut req = request();
    let cancel = AtomicBool::new(false);
    let a = provider("openrouter/a");
    let msg = a.stream(&req, &mut |_| {}, &cancel).unwrap();
    req.messages.push(msg);
    a.stream(&req, &mut |_| {}, &cancel).unwrap();
    provider("openrouter/b")
        .stream(&req, &mut |_| {}, &cancel)
        .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(
        requests[1]["messages"][0]["reasoning_details"],
        json!([encrypted, details])
    );
    assert_eq!(requests[2]["messages"], json!([]));
}

#[test]
fn oversized_item_sets_fail_before_dispatch() {
    let (url, server) = mock::server(vec![vec![
        json!({"type":"response.completed","response":{"output":vec![Value::Null;4097]}}),
    ]]);
    let p = OpenAiResponses::new("openai/test".parse().unwrap(), url, None);
    assert!(
        p.stream(&request(), &mut |_| {}, &Default::default())
            .unwrap_err()
            .to_string()
            .contains("item limit")
    );
    server.join().unwrap();
}

#[test]
fn cancel_wakes_silent_headers_and_body() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    for body in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let cancel = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut bytes = [0; 4096];
                let _ = stream.read(&mut bytes).unwrap();
                if body {
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 1000\r\n\r\ndata: ").unwrap();
                }
                tx.send(()).unwrap();
                while matches!(stream.read(&mut bytes), Ok(n) if n > 0) {}

                listener.set_nonblocking(true).unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut resumed = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("missing request after cancellation: {err}"),
                    }
                };
                resumed.set_nonblocking(false).unwrap();
                resumed.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                mock::read_request(&mut resumed);
                let body = "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                write!(resumed, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            });
            let flag = &cancel;
            scope.spawn(move || {
                rx.recv_timeout(Duration::from_secs(2)).unwrap();
                thread::sleep(Duration::from_millis(50));
                flag.store(true, Ordering::Release);
            });
            let p = OpenAiChat::new("openai/test".parse().unwrap(), url, None);
            let start = Instant::now();
            let _ = p.stream(&request(), &mut |_| {}, &cancel);
            assert!(start.elapsed() < Duration::from_secs(2));
            cancel.store(false, Ordering::Release);
            p.stream(&request(), &mut |_| {}, &cancel).unwrap();
        });
    }
}

#[test]
fn completed_tool_item_resolves_a_prior_in_progress_snapshot() {
    let call = json!({"type":"function_call","name":"read","call_id":"c","arguments":"{}"});
    let mut started = call.clone();
    started["status"] = json!("in_progress");
    let (url, server) = mock::server(vec![vec![
        json!({"type":"response.output_item.added","item":started}),
        json!({"type":"response.output_item.done","item":call}),
        json!({"type":"response.completed","response":{}}),
    ]]);
    let p = OpenAiResponses::new("openai/test".parse().unwrap(), url, None);
    let message = p
        .stream(&request(), &mut |_| {}, &Default::default())
        .unwrap();
    assert_eq!(message.stop_reason, Some(StopReason::ToolUse));
    server.join().unwrap();
}

#[test]
fn chat_keeps_parallel_calls_apart_under_one_index() {
    let call = |id: &str, name: &str, args: &str| json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"function":{"name":name,"arguments":args}}]}}]});
    let end = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
    let (url, server) = mock::server(vec![
        // Every call under index 0.
        vec![
            call("a", "read", r#"{"path":"one"}"#),
            call("b", "read", r#"{"path":"two"}"#),
            end.clone(),
            json!("[DONE]"),
        ],
        // The id and the name repeated in each fragment.
        vec![
            call("a", "read", r#"{"path":"#),
            call("a", "read", r#""one"}"#),
            end.clone(),
            json!("[DONE]"),
        ],
        // Fragments of both calls in turn, then one that names neither.
        vec![
            call("a", "read", r#"{"pa"#),
            call("b", "read", r#"{"path""#),
            call("a", "read", r#"th":"one"}"#),
            call("b", "read", r#":"tw"#),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"o\"}"}}]}}]}),
            end.clone(),
            json!("[DONE]"),
        ],
        // The unnamed fragment follows the call that spoke last, not the newest one.
        vec![
            call("a", "read", r#"{"path""#),
            call("b", "read", r#"{"path":"two"}"#),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"arguments":":"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"\"one\"}"}}]}}]}),
            end,
            json!("[DONE]"),
        ],
    ]);
    let chat = OpenAiChat::new("custom/a".parse().unwrap(), &url, None);
    let calls = || {
        chat.stream(&request(), &mut |_| {}, &AtomicBool::new(false))
            .unwrap()
            .content
            .into_iter()
            .map(|b| match b {
                Block::ToolCall {
                    id,
                    name,
                    arguments,
                } => (id, name, arguments),
                other => panic!("unexpected block {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    let expected = |id: &str, path: &str| (id.into(), "read".into(), json!({"path":path}));
    assert_eq!(calls(), vec![expected("a", "one"), expected("b", "two")]);
    assert_eq!(calls(), vec![expected("a", "one")]);
    for _ in 0..2 {
        assert_eq!(calls(), vec![expected("a", "one"), expected("b", "two")]);
    }
    server.join().unwrap();
}

/// Serve every request on one connection, the end of each response a little late.
fn one_connection(responses: Vec<Vec<Value>>) -> (String, std::thread::JoinHandle<()>) {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        for response in responses {
            mock::read_request(&mut stream);
            let events: String = response
                .iter()
                .map(|v| match v.as_str() {
                    Some(text) => format!("data: {text}\n\n"),
                    None => format!("data: {v}\n\n"),
                })
                .collect();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{events}\r\n", events.len()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            write!(stream, "0\r\n\r\n").unwrap();
        }
    });
    (url, server)
}

#[test]
fn the_next_request_reuses_the_connection() {
    let run = |provider: &dyn Provider| {
        for _ in 0..3 {
            provider
                .stream(&request(), &mut |_| {}, &AtomicBool::new(false))
                .unwrap();
            // Tools run between two requests.
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    };
    let (url, server) = one_connection(vec![
        vec![
            json!({"type":"response.completed","response":{"output":[]}})
        ];
        3
    ]);
    run(&OpenAiResponses::new(
        "openai/a".parse().unwrap(),
        url,
        None,
    ));
    server.join().unwrap();
    let (url, server) = one_connection(vec![
        vec![
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
            json!("[DONE]")
        ];
        3
    ]);
    run(&OpenAiChat::new("openrouter/a".parse().unwrap(), url, None));
    server.join().unwrap();
    let (url, server) = one_connection(vec![
        vec![
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
            json!({"type":"message_stop"})
        ];
        3
    ]);
    run(&Anthropic::new("anthropic/a".parse().unwrap(), url, ""));
    server.join().unwrap();
}

#[test]
fn refused_answers_report_their_usage() {
    let (url, server) = mock::server(vec![
        vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":1000,"output_tokens":1}}}),
            json!({"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{"output_tokens":100}}),
        ],
        vec![
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
            json!({"type":"message_stop"}),
        ],
    ]);
    let model: harn::provider::ModelRef = "anthropic/a".parse().unwrap();
    let mut agent = harn::agent::Agent::new(
        Box::new(Anthropic::new(model.clone(), &url, "")),
        model,
        vec![],
        std::env::temp_dir(),
    );
    agent.prompt("go", &mut |_| {}).unwrap_err();
    let (total, last, _) = agent.meter.context(&agent.model);
    assert_eq!((total.input, total.output, last), (1000, 100, 1000));
    // A server that reports nothing leaves the usage unknown, not zero.
    agent.prompt("go", &mut |_| {}).unwrap();
    assert_eq!(agent.messages.last().unwrap().usage, None);
    server.join().unwrap();
}
