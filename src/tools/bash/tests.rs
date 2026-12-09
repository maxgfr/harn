use super::*;
fn ctx(dir: &tempfile::TempDir) -> ToolCtx {
    let mut ctx = ToolCtx::new(dir.path().into(), Default::default());
    ctx.spool_dir = dir.path().join("spool");
    ctx
}
#[test]
fn exit_and_truncate() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(&dir);
    let r = Bash.run(
        &json!({"command":"printf hello; printf error >&2; exit 7"}),
        &ctx,
    );
    assert!(r.is_error);
    assert!(r.content.contains("helloerror\n[exit 7"));
    let r = Bash.run(&json!({"command":"printf '%050001d' 0"}), &ctx);
    assert!(!r.is_error);
    assert!(r.content.contains("truncated 10001 chars"));
    assert_eq!(
        fs::metadata(ctx.spool_dir.join("2.txt")).unwrap().len(),
        50001
    );
}
#[test]
fn timeout_kills_group() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(&dir);
    let r = Bash.run(
        &json!({"command":"(sleep 2; touch survived) & wait","timeout_s":1}),
        &ctx,
    );
    assert!(r.is_error);
    assert!(r.content.contains("timed out"));
    thread::sleep(Duration::from_millis(1200));
    assert!(!dir.path().join("survived").exists());
}
#[test]
fn cancel_kills_command() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx(&dir);
    let cancel = ctx.cancel.clone();
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        cancel.store(true, Ordering::Relaxed);
    });
    let r = Bash.run(&json!({"command":"sleep 20"}), &ctx);
    trigger.join().unwrap();
    assert!(r.is_error);
    assert!(r.content.contains("cancelled"));
}

#[test]
fn cleanup_removes_only_expired_spools() {
    use std::fs::FileTimes;
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("session");
    fs::create_dir(&nested).unwrap();
    let old = nested.join("1.txt");
    let fresh = nested.join("2.txt");
    let other = nested.join("keep.log");
    let time = SystemTime::now() - Duration::from_secs(8 * 86400);
    for path in [&old, &other] {
        File::create(path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
    }
    File::create(&fresh).unwrap();
    std::os::unix::fs::symlink(&other, nested.join("3.txt")).unwrap();
    cleanup_spools(dir.path());
    assert!(!old.exists());
    assert!(fresh.exists() && other.exists() && nested.join("3.txt").exists());
}

#[test]
fn bounded_capture_and_normal_background_exit() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = File::create(dir.path().join("capture")).unwrap();
    let mut left = 3;
    let mut truncated = false;
    capture(&mut &b"abcdef"[..], &mut file, &mut left, &mut truncated).unwrap();
    assert!(truncated);
    assert_eq!(fs::read(dir.path().join("capture")).unwrap(), b"abc");
    let ctx = ctx(&dir);
    let result = Bash.run(&json!({"command":"(sleep 0.2; touch escaped) &"}), &ctx);
    assert!(!result.is_error);
    thread::sleep(Duration::from_millis(300));
    assert!(!dir.path().join("escaped").exists());
}
#[test]
fn env_filter() {
    for name in [
        "API_KEY",
        "token",
        "MySecret",
        "PASSWORD",
        "PASSWD",
        "CREDENTIALS",
        "AUTHORIZATION",
        "SERVICE_AUTH",
        "PRIVATE_DATA",
        "COOKIE",
        "SESSION_ID",
        "DATABASE_URL",
        "OPENAI_BASE_URL",
        "HARN_HOME",
        "BASH_ENV",
        "ENV",
    ] {
        assert!(!keep_var(name));
    }
    for name in ["PATH", "HOME", "SSH_AUTH_SOCK", "GPG_TTY", "TERM"] {
        assert!(keep_var(name));
    }
}

#[test]
fn custom_provider_credential_overrides_allowed_environment() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::ProviderConfig {
            api: "openai-chat".into(),
            base_url: "http://localhost".into(),
            api_key_env: Some("HOME".into()),
        },
    );
    let model = "custom/model".parse().unwrap();
    let provider = crate::provider::from_model_ref(&model, &config).unwrap();
    let agent = crate::agent::Agent::new(provider, model, vec![], dir.path().to_owned());
    let mut ctx = agent.tool_ctx;
    ctx.spool_dir = dir.path().join("spool");
    let result = Bash.run(
        &json!({"command":"test -z \"$HOME\" && test -n \"$PATH\""}),
        &ctx,
    );
    assert!(!result.is_error, "{}", result.content);
}

#[test]
fn aggregate_quota_reserves_capacity_for_simultaneous_writers() {
    let dir = tempfile::tempdir().unwrap();
    let used = File::create(dir.path().join("0.txt")).unwrap();
    used.set_len(TOTAL_LIMIT - CALL_LIMIT - 9).unwrap();
    let (active, limit) = reserve(&dir.path().join("1.txt"), None).unwrap();
    assert_eq!(limit, CALL_LIMIT);
    let (_last, limit) = reserve(&dir.path().join("2.txt"), None).unwrap();
    assert_eq!(limit, 9);
    assert!(reserve(&dir.path().join("3.txt"), None).is_err());
    // A fork in another test can inherit the descriptor until exec.
    let _inherited = active.0.try_clone().unwrap();
    drop(active);
    assert_eq!(reserve(&dir.path().join("4.txt"), None).unwrap().1, 9);
}
