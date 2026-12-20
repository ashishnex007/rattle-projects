//! End-to-end checks of the `is` binary: it builds, runs and keeps its exit
//! code contract (0 ok, 2 usage error) on every CI platform.

use std::process::Command;

fn is() -> Command {
    Command::new(env!("CARGO_BIN_EXE_is"))
}

#[test]
fn version_reports_crate_and_protocol_versions() {
    let out = is().arg("--version").output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.trim(),
        format!(
            "is {} (protocol {})",
            env!("CARGO_PKG_VERSION"),
            is_proto::PROTOCOL_VERSION
        )
    );
}

#[test]
fn help_succeeds() {
    let out = is().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .starts_with("usage: is")
    );
}

#[test]
fn unknown_arguments_are_a_usage_error() {
    for args in [&["--bogus"][..], &[]] {
        let out = is().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "args: {args:?}");
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .starts_with("usage: is")
        );
    }
}
