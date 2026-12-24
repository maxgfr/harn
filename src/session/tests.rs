use super::*;
use crate::message::Replay;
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
fn replay_phases_round_trip_through_session() {
    let root = tempfile::tempdir().unwrap();
    let model = "chatgpt/test".parse().unwrap();
    let session = Session::create_at(root.path(), root.path(), &model).unwrap();
    let mut message = Message::assistant(&model);
    message.content = vec![
        Block::Text {
            text: "checking".into(),
        },
        Block::Thinking {
            text: "thinking".into(),
            signature: None,
            opaque: None,
        },
        Block::Text {
            text: "done".into(),
        },
    ];
    message.replay = Some(Replay {
        api: "openai-responses".into(),
        phases: [(0, "commentary".into()), (2, "final_answer".into())].into(),
        ..Default::default()
    });
    session.append_message(&message).unwrap();
    assert_eq!(session.load().unwrap().1, [message]);
}

#[test]
fn replay_phases_load_from_previous_build() {
    let root = tempfile::tempdir().unwrap();
    let model = "chatgpt/gpt-6.2-sol".parse().unwrap();
    let session = Session::create_at(root.path(), root.path(), &model).unwrap();
    let record = r#"{"type":"message","journaled":true,"message":{"role":"assistant","content":[{"type":"text","text":"noted."}],"model":{"provider":"chatgpt","model":"gpt-6.2-sol"},"usage":{"input":1599,"output":7,"cache_read":0,"cache_write":0},"stop_reason":"stop","replay":{"api":"openai-responses","phases":{"0":"final_answer"}}}}"#;
    let mut file = OpenOptions::new().append(true).open(&session.path).unwrap();
    writeln!(file, "{record}").unwrap();

    let (_, messages, _, _) = session.load().unwrap();
    assert_eq!(messages.len(), 1);
    let replay = messages[0].replay.as_ref().unwrap();
    assert_eq!(replay.api, "openai-responses");
    assert_eq!(replay.phases, [(0, "final_answer".into())].into());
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

#[test]
fn titles_list_and_remove_with_context_sidecar() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    let model = "anthropic/test".parse().unwrap();
    let session = Session::create_at(root.path(), &cwd, &model).unwrap();
    session
        .append_message(&Message::text(Role::User, "first prompt\nmore"))
        .unwrap();
    session.set_title("  Parser\n work ").unwrap();
    assert!(session.set_title(" ").is_err());
    let listed = Session::list_at(root.path(), &cwd).unwrap();
    assert_eq!(listed[0].label(), "Parser work");
    assert_eq!(listed[0].first_user_line, "first prompt");
    assert_eq!(session.load().unwrap().1.len(), 1);
    let sidecar = session
        .path
        .with_file_name(format!("{}.context.json", session.header.id));
    fs::write(&sidecar, "{}").unwrap();
    listed.into_iter().next().unwrap().session.remove().unwrap();
    assert!(!session.path.exists() && !sidecar.exists());
    // A transcript opened by path is not managed and cannot be removed.
    let other = Session::create_at(root.path(), &cwd, &model).unwrap();
    assert!(
        Session::open_at(root.path(), &other.path)
            .unwrap()
            .remove()
            .is_err()
    );
    assert!(other.path.exists());
}

#[test]
fn listings_name_a_conversation_after_its_first_prompt_not_a_note() {
    let root = tempfile::tempdir().unwrap();
    let model = "test/m".parse().unwrap();
    let session = Session::create_at(root.path(), root.path(), &model).unwrap();
    for text in ["[harn] The user ran a command", "first prompt"] {
        session
            .append_message(&Message::text(Role::User, text))
            .unwrap();
    }
    let listed = Session::list_at(root.path(), root.path()).unwrap();
    assert_eq!(listed[0].first_user_line, "first prompt");
}

#[test]
fn a_session_in_use_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let model = "test/m".parse().unwrap();
    let mut writer = Session::create_at(root.path(), root.path(), &model).unwrap();
    writer.claim().unwrap();
    let sidecar = writer
        .path
        .with_file_name(format!("{}.context.json", writer.header.id));
    fs::write(&sidecar, "{}").unwrap();
    let open = || Session::open_at(root.path(), Path::new(&writer.header.id)).unwrap();
    assert!(open().remove().unwrap_err().to_string().contains("busy"));
    assert!(sidecar.exists());
    writer
        .append_message(&Message::text(Role::User, "still saved"))
        .unwrap();
    // The writer may remove its own session, and a free one needs no write access.
    let free = Session::create_at(root.path(), root.path(), &model).unwrap();
    fs::set_permissions(&free.path, fs::Permissions::from_mode(0o400)).unwrap();
    let path = free.path.clone();
    free.remove().unwrap();
    assert!(!path.exists());
    let path = writer.path.clone();
    writer.remove().unwrap();
    assert!(!path.exists() && !sidecar.exists());
}

#[test]
fn previews_find_the_first_line_of_a_large_prompt() {
    let root = tempfile::tempdir().unwrap();
    let model = "test/m".parse().unwrap();
    let session = Session::create_at(root.path(), root.path(), &model).unwrap();
    session.append_system(&"s".repeat(200_000)).unwrap();
    let prompt = format!("résumé\n{}", "x".repeat(140_000));
    session
        .append_message(&Message::text(Role::User, prompt))
        .unwrap();
    session
        .append_message(&Message::text(Role::User, "second"))
        .unwrap();
    let list = Session::list_at(root.path(), root.path()).unwrap();
    assert_eq!(list[0].first_user_line, "résumé");
}
