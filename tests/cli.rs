//! Runs the `hb` binary.

use std::path::Path;
use std::process::{Command, Output};

fn hb() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hb"));
    for name in ["HB_PORT", "HB_DATA_DIR", "HB_DB_IN_MEM"] {
        command.env_remove(name);
    }
    command
}

/// Starts `hb` with a port that logs a warning.
fn hb_with_bad_port(data_dir: &Path) -> Command {
    let mut command = hb();
    command.env("HB_PORT", "99").env("HB_DATA_DIR", data_dir);
    command
}

fn stdout(out: &Output) -> &str {
    str::from_utf8(&out.stdout).unwrap()
}

fn stderr(out: &Output) -> &str {
    str::from_utf8(&out.stderr).unwrap()
}

#[test]
fn prints_version() {
    // Read here rather than through `honey_badger::version`, to test that too.
    // `make check` sets it.
    let expected = option_env!("HB_VERSION")
        .filter(|v| !v.is_empty())
        .unwrap_or("0.0.0");

    for flag in ["-version", "--version"] {
        let out = hb().arg(flag).output().unwrap();

        assert!(out.status.success());
        assert_eq!(stdout(&out).trim_end(), expected);
    }
}

#[test]
fn prints_help() {
    for flag in ["-h", "--help"] {
        let out = hb().arg(flag).output().unwrap();

        assert!(out.status.success());
        assert!(stdout(&out).starts_with("usage: hb"));
    }
}

#[test]
fn rejects_unknown_arguments() {
    let out = hb().arg("-config").output().unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("unknown argument: -config"));
}

#[test]
fn creates_data_dir_and_logs_with_timestamp() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("nested").join("data");

    let out = hb_with_bad_port(&data_dir).output().unwrap();

    assert!(data_dir.is_dir());
    // Until phase 4 adds the server.
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("not implemented yet"),
        "{}",
        stderr(&out)
    );

    let line = stderr(&out).lines().next().unwrap();
    let (time, message) = line.split_at("2026/12/23 20:15:00".len());
    let shape: String = time
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert_eq!(shape, "0000/00/00 00:00:00", "{line}");
    assert!(message.starts_with(" config WARN: HB_PORT"), "{line}");
}

#[test]
fn reports_unusable_data_dir() {
    let file = tempfile::NamedTempFile::new().unwrap();

    let out = hb().env("HB_DATA_DIR", file.path()).output().unwrap();

    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("cannot create data directory"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn survives_unwritable_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);

    let status = hb_with_bad_port(tmp.path())
        .stderr(writer)
        .status()
        .unwrap();

    // A panic would exit with 101.
    assert_eq!(status.code(), Some(1));
}
