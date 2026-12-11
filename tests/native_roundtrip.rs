use harn::{
    agent::{Agent, AgentEvent},
    message::{Block, Role},
    provider::{Event, ModelRef, Provider, anthropic::Anthropic, openai_chat::OpenAiChat},
    tools::default_tools,
};
use serde_json::json;

#[path = "support/sse.rs"]
mod mock;
use mock::server;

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
    for body in &requests {
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.last().unwrap()["cache_control"]["type"], "ephemeral");
        assert_eq!(body.to_string().matches("\"cache_control\"").count(), 3);
        assert!(body.get("tool_choice").is_none());
    }
    assert!(
        requests[1]["messages"][0]["content"][0]
            .get("cache_control")
            .is_none()
    );
    assert_eq!(requests[0]["tools"][0]["eager_input_streaming"], true);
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
fn ask_mode_requests_approval_for_every_native_call() {
    for approve in [false, true] {
        let (url, handle) = server(vec![
            vec![
                json!({"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call_1","name":"write","input":{}}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"hello.txt\",\"content\":\"hello\"}"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}),
                json!({"type":"message_stop"}),
            ],
            vec![
                json!({"type":"message_start","message":{"usage":{"input_tokens":12,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}),
                json!({"type":"message_stop"}),
            ],
        ]);
        let dir = tempfile::tempdir().unwrap();
        let model: ModelRef = "anthropic/test".parse().unwrap();
        let provider = Box::new(Anthropic::new(model.clone(), url, "test-key"));
        let mut agent = Agent::new(provider, model, default_tools(), dir.path().into());
        agent.ask_all = true;
        let reasons = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = reasons.clone();
        agent.approval = Some(Box::new(move |request| {
            seen.lock().unwrap().push(request.reason.clone());
            approve
        }));
        agent.prompt("Write the file.", &mut |_| {}).unwrap();
        assert_eq!(*reasons.lock().unwrap(), ["ask mode"]);
        assert_eq!(dir.path().join("hello.txt").exists(), approve);
        handle.join().unwrap();
    }
}

#[test]
fn openai_tool_roundtrip() {
    let (url, handle) = server(vec![
        vec![
            json!({"choices":[{"delta":{"reasoning_content":"think"}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"write","arguments":"{\"path\":\"hello.txt\","}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hello\"}"}}]}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":30,"cache_write_tokens":7}}}),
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
    assert_eq!((usage.input, usage.output, usage.cache_read), (63, 20, 30));
    assert_eq!(usage.cache_write, 7);
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["stream_options"]["include_usage"], true);
    assert_eq!(requests[0]["parallel_tool_calls"], true);
    assert_eq!(
        requests[0]["prompt_cache_key"],
        requests[1]["prompt_cache_key"]
    );
    assert!(
        requests[0]["prompt_cache_key"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let initial = requests[0]["messages"].as_array().unwrap();
    assert_eq!(
        requests[1]["messages"].as_array().unwrap()[..initial.len()],
        initial[..]
    );
    assert_eq!(
        requests[1]["messages"][2]["tool_calls"][0]["function"]["arguments"],
        r#"{"path":"hello.txt","content":"hello"}"#
    );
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
            json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":20,"input_tokens_details":{"cached_tokens":30,"cache_write_tokens":7}}}}),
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
    assert_eq!(messages[1].usage.unwrap().input, 63);
    assert_eq!(messages[1].usage.unwrap().cache_write, 7);
    let requests = handle.join().unwrap();
    assert!(requests[0].get("instructions").is_none());
    assert_eq!(
        requests[0]["input"][0],
        json!({"type":"message","role":"developer","content":"Test prompt"})
    );
    assert_eq!(requests[0]["parallel_tool_calls"], true);
    assert_eq!(requests[0]["tools"][0]["type"], "function");
    assert_eq!(requests[0]["max_output_tokens"], 32000);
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
    let items = &requests[1]["input"].as_array().unwrap()[1..];
    assert_eq!(items[1]["encrypted_content"], "opaque-ciphertext");
    assert_eq!(items[1]["summary"], reasoning["summary"]);
    assert!(items[1].get("id").is_none());
    assert_eq!(
        items[2]["arguments"],
        r#"{"path":"hello.txt","content":"hello"}"#
    );
    assert_eq!(items[2]["call_id"], "call_1");
    assert_eq!(items[3]["type"], "function_call_output");
    assert_eq!(items[3]["call_id"], "call_1");
}
