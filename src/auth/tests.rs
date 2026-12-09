use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn private_atomic_storage_and_host_id() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    let host = store.host_id().unwrap();
    assert_eq!(host.len(), "urn:uuid:".len() + 36);
    assert_eq!(&host[23..24], "4");
    assert_eq!(store.host_id().unwrap(), host);
    let _lock = store.lock().unwrap();
    store
        .save(&Accounts {
            active: Some(0),
            accounts: vec![Account {
                email: "test@example.test".into(),
                label: "test".into(),
                client_id: "issued".into(),
                sub: "subject".into(),
                access_token: "fake-access".into(),
                refresh_token: "fake-refresh".into(),
                id_token: "fake-id".into(),
                identity_nonce: None,
                scopes: vec![PLAN_SCOPE.into()],
                expires_at: 123,
            }],
        })
        .unwrap();
    let path = dir.path().join("auth.json");
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::set_permissions(
        dir.path().join("auth.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let data = store.load().unwrap();
    assert_eq!(
        fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(dir.path().join("auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(data.active, Some(0));
    assert!(data.accounts[0].access_token == "fake-access");
    assert!(data.accounts[0].refresh_token == "fake-refresh");
    assert_eq!(data.select(Some("test@example.test")).unwrap(), 0);
}

#[test]
fn failed_rotation_save_reports_remote_change_and_cleans_staging() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("auth.json")).unwrap();
    let store = Store::new(dir.path().into());
    let err = store.save_rotation(&Accounts::default()).unwrap_err();
    assert!(err.to_string().contains("rotated its credentials"));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
