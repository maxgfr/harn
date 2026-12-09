#![cfg(any(target_os = "linux", target_os = "macos"))]

use harn::{
    sandbox::Policy,
    tools::{Tool, ToolCtx, bash::Bash, edit::Edit, write::Write},
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

fn helper() -> PathBuf {
    env!("CARGO_BIN_EXE_harn").into()
}

fn context(workspace: &Path, spool: &Path, network: bool) -> ToolCtx {
    let mut ctx = ToolCtx::new(workspace.into(), Default::default());
    ctx.spool_dir = spool.into();
    ctx.sandbox = Some(Policy::workspace(workspace, spool, network, helper()).unwrap());
    ctx
}

#[test]
fn shell_children_and_file_tools_obey_the_workspace_boundary() {
    // All three directories are outside the allowed system temp directories.
    let fixture = tempfile::tempdir_in(harn::config::home_dir().unwrap()).unwrap();
    let workspace = fixture.path().join("work (quoted) \"dir\"");
    let spool = fixture.path().join("spool");
    fs::create_dir(&workspace).unwrap();
    let mut ctx = context(&workspace, &spool, true);
    let outside = fixture.path().join("outside");
    symlink(fixture.path(), workspace.join("link")).unwrap();
    for (command, succeeds) in [
        ("bash -c 'touch ./ok'", true),
        ("bash -c 'touch link/outside'", false),
    ] {
        let out = Bash.run(&json!({"command":command}), &ctx);
        assert_eq!(!out.is_error, succeeds, "{}", out.content);
    }
    assert!(workspace.join("ok").exists());
    symlink(&outside, workspace.join("dangling")).unwrap();
    for path in [
        outside.clone(),
        workspace.join("dangling"),
        workspace.join("link/outside"),
        workspace.join("../outside"),
    ] {
        let out = Write.run(&json!({"path":path,"content":"bad"}), &ctx);
        assert!(
            out.is_error && out.content.contains("is outside the workspace"),
            "{}",
            out.content
        );
    }
    assert!(!outside.exists());
    fs::write(&outside, "untouched").unwrap();
    symlink(&outside, workspace.join("linked-file")).unwrap();
    let out = Edit.run(
        &json!({"path":"linked-file","oldText":"untouched","newText":"bad"}),
        &ctx,
    );
    assert!(out.is_error && out.content.contains("[harn] sandbox:"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    for path in [workspace.join("sub/new"), spool.join("allowed")] {
        let out = Write.run(&json!({"path":path,"content":"before"}), &ctx);
        assert!(!out.is_error, "{}", out.content);
        let out = Edit.run(
            &json!({"path":path,"oldText":"before","newText":"after"}),
            &ctx,
        );
        assert!(!out.is_error, "{}", out.content);
        assert_eq!(fs::read_to_string(path).unwrap(), "after");
    }
    let out = Bash.run(&json!({"command":"cat link/outside"}), &ctx);
    assert!(!out.is_error && out.content.contains("untouched"));
    ctx.sandbox = None;
    let out = Bash.run(&json!({"command":"echo permitted > link/outside"}), &ctx);
    assert!(!out.is_error, "{}", out.content);
    let out = Write.run(&json!({"path":outside,"content":"permitted"}), &ctx);
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(fs::read_to_string(outside).unwrap(), "permitted");
}

#[cfg(target_os = "linux")]
#[test]
fn shell_metadata_changes_are_confined() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir_in(harn::config::home_dir().unwrap()).unwrap();
    let workspace = fixture.path().join("work");
    fs::create_dir(&workspace).unwrap();
    fs::write(fixture.path().join("outside"), "same").unwrap();
    fs::set_permissions(
        fixture.path().join("outside"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let ctx = context(&workspace, &fixture.path().join("spool"), true);
    let allowed = Bash.run(&json!({"command":"touch ok && chmod 640 ok"}), &ctx);
    assert!(!allowed.is_error, "{}", allowed.content);
    let denied = Bash.run(&json!({"command":"chmod 644 ../outside"}), &ctx);
    assert!(denied.is_error);
    assert_eq!(
        fixture
            .path()
            .join("outside")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn no_network_blocks_even_loopback() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = tempfile::tempdir().unwrap();
    for network in [true, false] {
        let ctx = context(dir.path(), &dir.path().join("spool"), network);
        let out = Bash.run(
            &json!({"command":format!("echo probe > /dev/tcp/127.0.0.1/{port}")}),
            &ctx,
        );
        assert_eq!(!out.is_error, network, "{}", out.content);
    }
}

#[test]
#[ignore = "requires a reachable example.com"]
fn curl_example_requires_shell_network_access() {
    let dir = tempfile::tempdir().unwrap();
    for network in [true, false] {
        let ctx = context(dir.path(), &dir.path().join("spool"), network);
        let out = Bash.run(
            &json!({"command":"curl -sS --max-time 10 https://example.com >/dev/null"}),
            &ctx,
        );
        assert_eq!(!out.is_error, network, "{}", out.content);
    }
}

#[test]
fn replaced_spool_fails_before_the_parent_writes() {
    let dir = tempfile::tempdir().unwrap();
    let spool = dir.path().join("spool");
    let outside = tempfile::tempdir_in(harn::config::home_dir().unwrap()).unwrap();
    let ctx = context(dir.path(), &spool, true);
    fs::rename(&spool, dir.path().join("moved")).unwrap();
    symlink(outside.path(), &spool).unwrap();
    let out = Bash.run(&json!({"command":"echo hello"}), &ctx);
    assert!(out.is_error);
    assert_eq!(outside.path().read_dir().unwrap().count(), 0);
}
