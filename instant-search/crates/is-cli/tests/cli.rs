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
fn bad_arguments_are_a_usage_error() {
    let cases: [&[&str]; 8] = [
        &["--bogus"],
        &[],
        &["search"],
        &["search", "-n"],
        &["search", "-n", "x", "a"],
        &["find"],
        &["find", "-n", "3"],
        &["open"],
    ];
    for args in cases {
        let out = is().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "args: {args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.starts_with("is: "), "args: {args:?}: {stderr}");
        assert!(stderr.contains("usage: is"), "args: {args:?}: {stderr}");
    }
}

/// Needs a running gozd (`gozd run --console`, elevated). Run with
/// `cargo test -p is-cli -- --ignored`.
#[test]
#[ignore]
fn status_and_search_against_a_live_gozd() {
    let out = is().arg("status").output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("gozd"), "{stdout}");

    let out = is()
        .args(["search", "-n", "5", "ext:exe"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.lines().count() <= 5, "{stdout}");
}
