use super::*;
use std::time::Duration;

#[test]
fn private_permissions_and_repair_missing_results_on_load() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    let home = root.path().join("harn");
    let model = "anthropic/test".parse().unwrap();
    let session = Session::create_at(&home, &cwd, &model).unwrap();
    for path in [
        &home,
        &home.join("sessions"),
        session.path.parent().unwrap(),
    ] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert_eq!(
        fs::metadata(&session.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::set_permissions(&session.path, fs::Permissions::from_mode(0o644)).unwrap();
    let calls = ["done", "pending"]
        .into_iter()
        .map(|id| Block::ToolCall {
            id: id.into(),
            name: "read".into(),
            arguments: serde_json::json!({"path":"x"}),
        })
        .collect();
    session
        .append_message(&Message::new(Role::Assistant, calls))
        .unwrap();
    session
        .append_message(&Message::new(
            Role::User,
            vec![Block::ToolResult {
                call_id: "done".into(),
                content: "ok".into(),
                is_error: false,
            }],
        ))
        .unwrap();
    let user_text = Message::text(Role::User, "previous failed resume");
    session.append_message(&user_text).unwrap();
    let (_, messages, _, _) = session.load().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2], user_text);
    assert_eq!(messages[1].content.len(), 2);
    assert!(
        matches!(&messages[1].content[1], Block::ToolResult {call_id, is_error: true, content} if call_id == "pending" && content == "[harn] cancelled")
    );
    let contents = fs::read_to_string(&session.path).unwrap();
    assert_eq!(session.load().unwrap().1, messages);
    assert_eq!(fs::read_to_string(&session.path).unwrap(), contents);
    assert_eq!(
        fs::metadata(&session.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn utc_timestamp() {
    assert_eq!(timestamp(UNIX_EPOCH), "19700101T000000");
    assert_eq!(
        timestamp(UNIX_EPOCH + Duration::from_secs(1709210096)),
        "20240229T123456"
    );
}

#[test]
fn round_trip_and_repair() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("a/b");
    let model = "anthropic/test".parse().unwrap();
    let s = Session::create_at(root.path(), &cwd, &model).unwrap();
    let msg = Message::text(Role::User, "hello\nworld");
    s.append_message(&msg).unwrap();
    s.append_claude_session("abc").unwrap();
    let mut file = OpenOptions::new().append(true).open(&s.path).unwrap();
    file.write_all(b"{\"type\":\"mess").unwrap();
    let (_, msgs, loaded_model, claude) = s.load().unwrap();
    assert_eq!(msgs, vec![msg]);
    assert_eq!(loaded_model, model);
    assert_eq!(claude.as_deref(), Some("abc"));
    let next = "openai/test".parse().unwrap();
    s.append_model_change(&next).unwrap();
    s.append_compaction("summary", 1).unwrap();
    let (_, msgs, loaded_model, claude) = s.load().unwrap();
    assert_eq!(msgs, vec![summary_message("summary")]);
    assert_eq!(loaded_model, next);
    assert_eq!(claude, None);
    assert_eq!(
        Session::open_at(root.path(), Path::new(&s.header.id[..6]))
            .unwrap()
            .path,
        s.path
    );
    let second = Session::create_at(root.path(), &cwd, &next).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    second
        .append_message(&Message::text(Role::User, "latest"))
        .unwrap();
    let list = Session::list_at(root.path(), &cwd).unwrap();
    assert_eq!(list[0].session.path, second.path);
    assert_eq!(list[1].first_user_line, "hello");
}

#[test]
fn live_writer_excludes_repair_and_started_results_recover_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut first =
        Session::create_at(dir.path(), dir.path(), &"test/model".parse().unwrap()).unwrap();
    first.claim().unwrap();
    let other = Session::open_at(dir.path(), &first.path).unwrap();
    let mut assistant = Message::assistant(&"test/model".parse().unwrap());
    for id in ["done", "started", "waiting"] {
        assistant.content.push(Block::ToolCall {
            id: id.into(),
            name: "write".into(),
            arguments: serde_json::json!({}),
        });
    }
    first.append_message(&assistant).unwrap();
    first.tool_started("done").unwrap();
    first
        .append_message(&Message::new(
            Role::User,
            vec![Block::ToolResult {
                call_id: "done".into(),
                content: "ok".into(),
                is_error: false,
            }],
        ))
        .unwrap();
    first.tool_started("started").unwrap();
    assert!(other.load().unwrap_err().to_string().contains("busy"));
    // A fork/dup can hold a second fd for the same open file description.
    let inherited = first
        .lease
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .0
        .try_clone()
        .unwrap();
    drop(first);
    let (_, messages, _, _) = other.load().unwrap();
    drop(inherited);
    assert_eq!(messages[1].content.len(), 3);
    assert!(
        matches!(&messages[1].content[1],Block::ToolResult{content,..} if content.contains("outcome unknown"))
    );
    assert!(
        matches!(&messages[1].content[2],Block::ToolResult{content,..} if content.contains("cancelled"))
    );
    assert_eq!(other.load().unwrap().1, messages);
}

#[test]
fn invalid_import_and_symlink_preserve_original_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let p = root.path().join("script");
    fs::write(&p, "#!/bin/sh\\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    let link = root.path().join("link");
    symlink(&p, &link).unwrap();
    for path in [&p, &link] {
        assert!(Session::open_at(root.path(), path).is_err());
    }
    assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o755);
}

#[test]
fn bounded_discovery_supports_long_paths_and_legacy_directories() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("deep/path/".repeat(60));
    let s = Session::create_at(root.path(), &cwd, &"test/m".parse().unwrap()).unwrap();
    fs::write(s.path.with_file_name("damaged.jsonl"), "bad\n").unwrap();
    assert_eq!(Session::list_at(root.path(), &cwd).unwrap().len(), 1);
    let s = Session::create_at(root.path(), root.path(), &"test/m".parse().unwrap()).unwrap();
    let old = root.path().join("sessions").join(legacy_slug(root.path()));
    fs::rename(s.path.parent().unwrap(), &old).unwrap();
    assert_eq!(Session::list_at(root.path(), root.path()).unwrap().len(), 1);
}

#[test]
fn managed_hard_link_cannot_change_imported_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let session = Session::create_at(dir.path(), dir.path(), &"test/m".parse().unwrap()).unwrap();
    let file = dir.path().join("external.jsonl");
    fs::hard_link(&session.path, &file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(session.load().is_err());
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o644);
}
