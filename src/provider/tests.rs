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
    assert_eq!(config.timeouts().connect, Some(Duration::from_secs(3)));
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
