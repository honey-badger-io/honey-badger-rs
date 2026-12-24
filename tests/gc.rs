//! Tests the GC thread through its log. In a file of its own, as a process has
//! only one logger.

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use honey_badger::config::Config;
use honey_badger::db::Databases;
use log::{Level, LevelFilter, Log, Metadata, Record};

struct Recorder(Mutex<Vec<(Level, String, String)>>);

static RECORDER: Recorder = Recorder(Mutex::new(Vec::new()));

impl Log for Recorder {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &Record<'_>) {
        self.0.lock().unwrap().push((
            record.level(),
            record.target().to_owned(),
            record.args().to_string(),
        ));
    }

    fn flush(&self) {}
}

fn count(message: &str) -> usize {
    let records = RECORDER.0.lock().unwrap();
    records.iter().filter(|r| r.2 == message).count()
}

#[test]
fn gc_runs_while_databases_open_and_stops_on_close() {
    log::set_logger(&RECORDER).unwrap();
    log::set_max_level(LevelFilter::Info);
    let tmp = tempfile::tempdir().unwrap();
    let dbs = Databases::new(&Config {
        data_dir: tmp.path().into(),
        in_memory: false,
        gc_period: Duration::from_millis(1),
        ..Config::default()
    })
    .unwrap();

    for index in 0..8 {
        let db = dbs.open(index).unwrap();
        db.set("key", "value", None).unwrap();
        assert!(db.get(b"key").unwrap().is_some());
    }
    let start = Instant::now();
    while count("Database 'db7' needs no GC") < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "GC did not run");
        thread::sleep(Duration::from_millis(5));
    }

    dbs.close();
    let runs = count("Database 'db0' needs no GC");
    thread::sleep(Duration::from_millis(50));
    assert_eq!(count("Database 'db0' needs no GC"), runs);
    assert_eq!(count("Closing database 'db0'"), 1);

    // Finding nothing to clean up is no reason to warn, and neither is closing
    // while GC runs.
    let records = RECORDER.0.lock().unwrap();
    for (level, target, message) in records.iter() {
        assert_eq!(*level, Level::Info, "{target}: {message}");
        assert!(target.starts_with("badger"), "{target}: {message}");
    }
}
