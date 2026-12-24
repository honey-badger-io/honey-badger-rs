//! Tests storage through the public API.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use honey_badger::config::Config;
use honey_badger::db::{Database, Databases, Error};

fn in_memory() -> Databases {
    Databases::new(&Config::default()).unwrap()
}

fn on_disk(data_dir: &Path) -> Databases {
    Databases::new(&Config {
        data_dir: data_dir.into(),
        in_memory: false,
        ..Config::default()
    })
    .unwrap()
}

/// Waits until `key` is gone.
fn wait_for_expiry(db: &Database, key: &[u8]) {
    let start = Instant::now();
    while db.get(key).unwrap().is_some() {
        assert!(start.elapsed() < Duration::from_secs(20), "never expired");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn gets_what_was_set() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();

    assert_eq!(db.get(b"key").unwrap(), None);

    db.set("key", [1, 2, 3], None).unwrap();
    assert_eq!(db.get(b"key").unwrap().unwrap(), [1, 2, 3]);

    db.set("key", "", None).unwrap();
    assert_eq!(db.get(b"key").unwrap().unwrap(), b"");

    // Neither keys nor values need to be UTF-8.
    db.set([0, 0xff, b'\r', b'\n'], [0xfe, 0], None).unwrap();
    assert_eq!(
        db.get(&[0, 0xff, b'\r', b'\n']).unwrap().unwrap(),
        [0xfe, 0]
    );
}

#[test]
fn rejects_empty_keys() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();

    assert!(matches!(db.get(b""), Err(Error::EmptyKey)));
    assert!(matches!(db.set("", "x", None), Err(Error::EmptyKey)));
    assert!(matches!(db.delete(b""), Err(Error::EmptyKey)));
}

#[test]
fn stores_values_over_1_mib() {
    let value = vec![7; (1 << 20) + 1];
    let tmp = tempfile::tempdir().unwrap();

    for dbs in [in_memory(), on_disk(tmp.path())] {
        let db = dbs.open(0).unwrap();
        db.set("big", value.clone(), None).unwrap();
        assert!(db.get(b"big").unwrap().unwrap() == value);
    }
}

#[test]
fn delete_reports_whether_the_key_existed() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();
    db.set("key", "value", None).unwrap();

    assert!(db.delete(b"key").unwrap());
    assert_eq!(db.get(b"key").unwrap(), None);
    assert!(!db.delete(b"key").unwrap());
    assert!(!db.delete(b"missing").unwrap());
}

#[test]
fn delete_retries_on_conflict() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();
    let done = AtomicBool::new(false);

    thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                db.set("key", "value", None).unwrap();
            }
        });
        // Collected first: a panic in here would leave the writer running.
        let results: Vec<_> = (0..2000).map(|_| db.delete(b"key")).collect();
        done.store(true, Ordering::SeqCst);

        for result in results {
            result.unwrap();
        }
    });
}

#[test]
fn only_one_concurrent_delete_counts() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();

    for _ in 0..100 {
        db.set("key", "value", None).unwrap();
        let deleted = thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|_| s.spawn(|| db.delete(b"key").unwrap()))
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .filter(|d| *d)
                .count()
        });
        assert_eq!(deleted, 1);
    }
}

#[test]
fn keys_expire() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();

    // Before setting it, so a slow machine only makes the time longer.
    let start = Instant::now();
    db.set("key", "value", Some(Duration::from_secs(3)))
        .unwrap();
    db.set("kept", "value", Some(Duration::from_secs(3)))
        .unwrap();
    // Setting a key again removes its TTL.
    db.set("kept", "value", None).unwrap();

    // Up to a second early, as expiry times are whole seconds.
    wait_for_expiry(&db, b"key");
    let elapsed = start.elapsed();
    assert!(elapsed > Duration::from_millis(1500), "{elapsed:?}");
    assert!(!db.delete(b"key").unwrap(), "an expired key is missing");
    assert!(db.get(b"kept").unwrap().is_some());
}

#[test]
fn huge_ttls_do_not_overflow() {
    let dbs = in_memory();
    let db = dbs.open(0).unwrap();

    for secs in [i64::MAX as u64, u64::MAX] {
        db.set("key", "value", Some(Duration::from_secs(secs)))
            .unwrap();
        assert!(db.get(b"key").unwrap().is_some(), "{secs}");
    }
}

#[test]
fn databases_are_separate_and_opened_once() {
    let dbs = in_memory();
    let db0 = dbs.open(0).unwrap();
    let db1 = dbs.open(1).unwrap();

    db0.set("key", "value", None).unwrap();

    assert!(Arc::ptr_eq(&db0, &dbs.open(0).unwrap()));
    assert_eq!(db1.get(b"key").unwrap(), None);
}

#[test]
fn concurrent_opens_share_one_database() {
    let tmp = tempfile::tempdir().unwrap();
    let dbs = on_disk(tmp.path());

    let opened: Vec<_> = thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(|| dbs.open(0).unwrap())).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });

    assert!(opened.iter().all(|db| Arc::ptr_eq(db, &opened[0])));
}

#[test]
fn on_disk_data_survives_reopening() {
    let tmp = tempfile::tempdir().unwrap();
    {
        let dbs = on_disk(tmp.path());
        let db = dbs.open(0).unwrap();
        db.set("key", "value", None).unwrap();
        db.set("deleted", "value", None).unwrap();
        db.delete(b"deleted").unwrap();
        db.set("short", "value", Some(Duration::from_secs(1)))
            .unwrap();
        db.set("long", "value", Some(Duration::from_secs(3600)))
            .unwrap();
        dbs.open(3).unwrap().set("key", "three", None).unwrap();
        drop(db);
        dbs.close();
    }
    // The names the Go server uses.
    assert!(tmp.path().join("db0").is_dir());
    assert!(tmp.path().join("db3").is_dir());

    let dbs = on_disk(tmp.path());
    let db = dbs.open(0).unwrap();
    assert_eq!(db.get(b"key").unwrap().unwrap(), b"value");
    assert_eq!(db.get(b"deleted").unwrap(), None);
    assert_eq!(db.get(b"long").unwrap().unwrap(), b"value");
    wait_for_expiry(&db, b"short");
    assert_eq!(dbs.open(3).unwrap().get(b"key").unwrap().unwrap(), b"three");
}

#[test]
fn in_memory_databases_write_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dbs = Databases::new(&Config {
        data_dir: tmp.path().into(),
        ..Config::default()
    })
    .unwrap();

    dbs.open(0).unwrap().set("key", "value", None).unwrap();
    dbs.close();

    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
}

#[test]
fn a_failed_open_can_be_retried() {
    let tmp = tempfile::tempdir().unwrap();
    let blocker = tmp.path().join("db0");
    std::fs::write(&blocker, "not a directory").unwrap();
    let dbs = on_disk(tmp.path());

    assert!(dbs.open(0).is_err());
    std::fs::remove_file(blocker).unwrap();
    dbs.open(0).unwrap();
}

#[test]
fn nothing_opens_after_close() {
    let dbs = in_memory();
    dbs.open(0).unwrap();

    dbs.close();
    dbs.close();

    assert!(matches!(dbs.open(0), Err(Error::DbClosed)));
}

#[test]
fn a_database_in_use_closes_with_its_last_user() {
    let tmp = tempfile::tempdir().unwrap();
    let dbs = on_disk(tmp.path());
    let db = dbs.open(0).unwrap();

    dbs.close();
    db.set("key", "value", None).unwrap();
    drop(db);

    // Opening needs the directory lock, so the first one must be closed.
    let db = on_disk(tmp.path()).open(0).unwrap();
    assert_eq!(db.get(b"key").unwrap().unwrap(), b"value");
}

#[test]
fn only_the_owner_can_enter_database_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let dbs = on_disk(tmp.path());

    dbs.open(0).unwrap();

    let mode = tmp.path().join("db0").metadata().unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o700);
}

fn value_log_files(db_dir: &Path) -> BTreeSet<OsString> {
    db_dir
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| Path::new(name).extension().is_some_and(|e| e == "vlog"))
        .collect()
}

#[test]
fn gc_reclaims_space_without_losing_data() {
    const ROUNDS: u8 = 8;
    let tmp = tempfile::tempdir().unwrap();
    let db_dir = tmp.path().join("db0");

    // Values this large go to the value log, and every open starts a new file of
    // it. Keys 0 to 3 are overwritten each round; 4 and 5 stay in the first file.
    for round in 0..ROUNDS {
        let dbs = on_disk(tmp.path());
        let db = dbs.open(0).unwrap();
        for key in 0..if round == 0 { 6 } else { 4 } {
            db.set([key], vec![round; (1 << 20) + 1], None).unwrap();
        }
    }
    let before = value_log_files(&db_dir);

    let dbs = Databases::new(&Config {
        data_dir: tmp.path().into(),
        in_memory: false,
        gc_period: Duration::from_millis(20),
        ..Config::default()
    })
    .unwrap();
    let db = dbs.open(0).unwrap();
    let check_data = || {
        for key in 0..6 {
            let value = db.get(&[key]).unwrap().expect("a key was lost");
            assert_eq!(value.len(), (1 << 20) + 1);
            assert_eq!(value[0], if key < 4 { ROUNDS - 1 } else { 0 });
        }
    };

    // Reads while GC moves values.
    let start = Instant::now();
    while value_log_files(&db_dir).is_superset(&before) {
        assert!(start.elapsed() < Duration::from_secs(30), "nothing freed");
        check_data();
    }
    check_data();
}
