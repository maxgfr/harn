use super::*;
#[test]
fn retry_status_and_header() {
    let mut err = ProviderError::new("retry");
    err.status = Some(429);
    err.retry_after = Some(Duration::ZERO);
    let mut count = 0;
    let result = with_retry(&AtomicBool::new(false), || {
        count += 1;
        Err::<(), _>(err.clone())
    });
    assert!(result.is_err());
    assert_eq!(count, 5);
    err.status = Some(401);
    assert!(!err.retryable());
    assert_eq!(retry_delay("5", UNIX_EPOCH), Some(Duration::from_secs(5)));
    assert_eq!(
        retry_delay("Thu, 01 Jan 1970 00:00:05 GMT", UNIX_EPOCH),
        Some(Duration::from_secs(5))
    );
    assert!(retry_delay("bad", UNIX_EPOCH).is_none());
}

#[test]
fn streaming_timeouts_are_idle_not_total() {
    let agent = streaming_agent(false);
    let config = agent.config();
    assert_eq!(config.timeouts().connect, Some(Duration::from_secs(10)));
    assert_eq!(config.timeout_per_read(), Some(Duration::from_secs(300)));
    assert_eq!(config.timeouts().global, None);
    assert_eq!(config.timeouts().recv_body, None);
    let timeout = ProviderError::io(ureq::Error::Timeout(ureq::Timeout::PerRead).into_io());
    assert!(timeout.retryable());
    assert!(timeout.to_string().contains("timed out"));
}

#[test]
fn model_ref_parsing() {
    let model: ModelRef = "openrouter/anthropic/claude-sonnet".parse().unwrap();
    assert_eq!(model.provider, "openrouter");
    assert_eq!(model.model, "anthropic/claude-sonnet");
    for bad in ["", "openai", "/model", "openai/"] {
        assert!(bad.parse::<ModelRef>().is_err());
    }
}

#[test]
fn stream_errors_with_an_http_status_or_a_server_type_are_retried() {
    let error = |value| ProviderError::stream_error(&value);
    // OpenRouter: the 200 was already sent, so the status travels in `code`.
    let gateway = error(serde_json::json!({"code":502,"message":"Provider disconnected"}));
    assert!(gateway.retryable());
    assert!(gateway.to_string().contains("HTTP 502"), "{gateway}");
    assert!(error(serde_json::json!({"code":429,"message":"Rate limit exceeded"})).retryable());
    for kind in ["api_error", "timeout_error"] {
        assert!(
            error(serde_json::json!({"type":kind})).retryable(),
            "{kind}"
        );
    }
    for value in [
        serde_json::json!({"code":400}),
        serde_json::json!({"code":7}),
        serde_json::json!({"type":"invalid_request_error"}),
    ] {
        assert!(!error(value.clone()).retryable(), "{value}");
    }
}

#[test]
fn retry_code_and_excessive_server_delay() {
    let mut err =
        ProviderError::stream_error(&serde_json::json!({"type":"error","code":"server_error"}));
    assert!(err.retryable());
    err.retry_after = Some(Duration::from_secs(86400));
    let mut attempts = 0;
    let err = with_retry(&Default::default(), || {
        attempts += 1;
        Err::<(), _>(err.clone())
    })
    .unwrap_err();
    assert_eq!(attempts, 1);
    assert!(err.to_string().contains("86400"));
}

#[test]
fn context_overflow_is_recognized_in_the_words_of_each_server() {
    let refused = |message: &str| {
        ProviderError::stream_error(&serde_json::json!({"message":message})).body
            == Some("context_length_exceeded".into())
    };
    for message in [
        "prompt is too long: 210000 tokens > 200000 maximum",
        "input length and `max_tokens` exceed context limit: 188240 + 21333 > 200000, decrease input length or `max_tokens` and try again",
        "request (53463 tokens) exceeds the available context size (40960 tokens), try increasing it",
        "The input token count (1189139) exceeds the maximum number of tokens allowed (1048575).",
        "This model's maximum prompt length is 131072 but the request contains 537812 tokens.",
    ] {
        assert!(refused(message), "{message}");
    }
    for message in [
        "max_tokens: 100000 > 8192, which is the maximum allowed number of output tokens",
        "Rate limit reached: limit 200000 input tokens per minute",
    ] {
        assert!(!refused(message), "{message}");
    }
}

#[test]
fn an_unreachable_server_is_named_and_retried_unless_it_is_local() {
    use ureq::Error;
    let remote = "https://api.example.com/v1/messages";
    for (error, reason) in [
        (Error::HostNotFound, "host not found"),
        (Error::Timeout(ureq::Timeout::Connect), "timed out"),
        (
            Error::Io(std::io::ErrorKind::ConnectionRefused.into()),
            "connection refused",
        ),
    ] {
        let e = http::send_error(error, remote);
        assert_eq!(
            e.to_string(),
            format!("could not reach api.example.com: {reason}")
        );
        assert!(e.retryable() && e.unreachable);
    }
    let refused = || Error::Io(std::io::ErrorKind::ConnectionRefused.into());
    for local in ["http://localhost:11434/v1", "http://[::1]:1/v1"] {
        assert!(!http::send_error(refused(), local).retryable());
    }
}

#[test]
fn an_overflow_is_never_sent_again_unchanged() {
    let error = |value| ProviderError::stream_error(&value);
    let busy = error(serde_json::json!({"code":"server_is_overloaded","message":"Try later"}));
    assert!(busy.retryable());
    assert!(busy.to_string().ends_with(": Try later"), "{busy}");
    let long = error(
        serde_json::json!({"type":"server_error","message":"maximum context length exceeded"}),
    );
    assert!(long.is_context_overflow() && !long.retryable());
}
