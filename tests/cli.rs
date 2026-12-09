use std::process::Command;

#[test]
fn version() {
    let output = Command::new(env!("CARGO_BIN_EXE_harn"))
        .arg("--version")
        .output()
        .expect("run harn --version");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).expect("UTF-8 version output"),
        format!("harn {}\n", harn::VERSION)
    );
}

#[test]
fn help() {
    let output = Command::new(env!("CARGO_BIN_EXE_harn"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("--model")
    );
}
