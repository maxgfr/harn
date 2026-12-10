use super::*;

fn request() -> Request {
    Request {
        system: String::new(),
        session_id: String::new(),
        messages: vec![],
        tools: vec![],
        max_tokens: 8192,
        reasoning: None,
    }
}

#[test]
fn reasoning_payload() {
    let adapter = OpenAiResponses::new("openai/test".parse().unwrap(), "http://localhost", None);
    let mut request = request();
    assert!(adapter.payload(&request).get("reasoning").is_none());
    for level in ["none", "minimal", "low", "medium", "high", "xhigh"] {
        request.reasoning = Some(level.into());
        let body = adapter.payload(&request);
        assert_eq!(body["reasoning"], json!({"effort":level,"summary":"auto"}));
        assert!(body.get("reasoning_effort").is_none());
    }
}

#[test]
fn phase_namespace_and_output_survive_model_change_or_become_text_handoff() {
    let source = "chatgpt/first".parse().unwrap();
    let mut m = Message::assistant(&source);
    m.content = vec![
        Block::Text {
            text: "Checking".into(),
        },
        Block::ToolCall {
            id: "c".into(),
            name: "read".into(),
            arguments: json!({"path":"x"}),
        },
    ];
    m.replay = Some(Replay {
        api: "openai-responses".into(),
        phases: [(0, "commentary".into())].into(),
        namespaces: [("c".into(), "original".into())].into(),
        ..Default::default()
    });
    let mut req = request();
    req.messages = vec![
        m,
        Message::new(
            Role::User,
            vec![Block::ToolResult {
                call_id: "c".into(),
                content: "ok".into(),
                is_error: false,
            }],
        ),
    ];
    let payload =
        |model: &str| OpenAiResponses::new(model.parse().unwrap(), "", None).payload(&req);
    let same = payload("chatgpt/second");
    assert_eq!(same["input"][0]["phase"], "commentary");
    assert_eq!(same["input"][1]["namespace"], "original");
    assert_eq!(same["input"][2]["namespace"], "original");
    assert_eq!(same["input"][2]["name"], "read");
    let other = payload("openai/another");
    assert!(other["input"][0].get("phase").is_none());
    assert!(
        other["input"][2]["content"]
            .as_str()
            .unwrap()
            .contains("ok")
    );
}

#[test]
fn user_images_are_input_images() {
    let adapter = OpenAiResponses::new("openai/test".parse().unwrap(), "http://localhost", None);
    let mut req = request();
    req.messages = vec![Message::new(
        Role::User,
        vec![
            Block::Text {
                text: "see @a.png".into(),
            },
            Block::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            },
        ],
    )];
    let body = adapter.payload(&req);
    assert_eq!(
        body["input"][1]["content"][0],
        json!({"type":"input_image","image_url":"data:image/png;base64,AAAA"})
    );
}
