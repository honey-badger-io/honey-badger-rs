//! Runs the `hb` binary.

use std::process::{Command, Output};

fn hb(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hb"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_version() {
    for flag in ["-version", "--version"] {
        let out = hb(&[flag]);

        assert!(out.status.success());
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim_end(),
            honey_badger::version()
        );
    }
}

#[test]
fn rejects_unknown_arguments() {
    let out = hb(&["-config"]);

    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("unknown argument: -config")
    );
}
