#![forbid(unsafe_code)]

use std::process::{Command, Output, Stdio};

fn vigil_lock(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vigil-lock"))
        .args(args)
        .env_remove("USER")
        .env_remove("LOGNAME")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn help_prints_the_flags_and_succeeds_without_a_user() {
    for args in [&["--help"][..], &["-h"], &["--wait", "--help"]] {
        let output = vigil_lock(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(stderr.contains("--warn"), "{args:?}: {stderr}");
    }
}

#[test]
fn a_bad_warn_is_one_line_and_exits_2() {
    let output = vigil_lock(&["--warn", "4x"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("4x"), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}
