//! The numbered databases that `SELECT` chooses from, stored with badger-rs.

use std::collections::BTreeMap;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use badger::{DB, Entry, Options};

use crate::config::Config;

pub use badger::{Error, Result};

/// The log target of this module, so its records show `badger` as their source,
/// like in the Go server.
const LOG: &str = "badger";

/// Rewrite a value log file once this share of it is garbage.
const GC_DISCARD_RATIO: f64 = 0.5;

/// Longer TTLs are cut to this, as adding them to the current time could overflow.
const MAX_TTL: Duration = Duration::from_secs(i64::MAX as u64);

/// One open database.
pub struct Database {
    db: DB,
}

impl Database {
    /// The value of `key`, or `None` if it is missing or expired.
    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let txn = self.db.new_transaction(false);
        match txn.get(key) {
            Ok(item) => item.value_copy().map(Some),
            Err(e) if matches!(e.root(), Error::KeyNotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Stores `value`, replacing any earlier value and TTL. Expiry has a
    /// resolution of one second; a zero TTL expires at once.
    pub fn set(
        &self,
        key: impl Into<Vec<u8>>,
        value: impl Into<Vec<u8>>,
        ttl: Option<Duration>,
    ) -> Result<()> {
        let mut entry = Entry::new(key, value);
        if let Some(ttl) = ttl {
            entry = entry.with_ttl(ttl.min(MAX_TTL));
        }
        self.db.update(|txn| txn.set_entry(entry))
    }

    /// Deletes `key` and reports whether it existed.
    pub fn delete(&self, key: &[u8]) -> Result<bool> {
        loop {
            let result = self.db.update(|txn| match txn.get(key) {
                Ok(_) => txn.delete(key).map(|()| true),
                Err(e) if matches!(e.root(), Error::KeyNotFound) => Ok(false),
                Err(e) => Err(e),
            });
            match result {
                // The key was written after we read it, so read it again.
                Err(e) if matches!(e.root(), Error::Conflict) => {}
                result => return result,
            }
        }
    }
}

/// Opens databases on first use, runs GC on them, and closes them.
///
/// Dropping it closes the databases too, but [`Databases::close`] makes the
/// moment explicit.
pub struct Databases {
    shared: Arc<Shared>,
    /// `None` for in-memory databases, and once closed.
    gc: Mutex<Option<GcThread>>,
}

/// What the GC thread needs too.
struct Shared {
    /// The parent directory of the databases, or `None` to keep them in memory.
    data_dir: Option<PathBuf>,
    open: Mutex<BTreeMap<usize, Arc<Database>>>,
    closing: AtomicBool,
}

struct GcThread {
    /// Dropping it wakes the thread, which then exits.
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Databases {
    /// Opens no database yet. For on-disk databases, starts the GC thread.
    pub fn new(config: &Config) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            data_dir: (!config.in_memory).then(|| config.data_dir.clone()),
            open: Mutex::default(),
            closing: AtomicBool::new(false),
        });
        let gc = if config.in_memory {
            None
        } else {
            Some(GcThread::start(Arc::clone(&shared), config.gc_period)?)
        };
        Ok(Databases {
            shared,
            gc: Mutex::new(gc),
        })
    }

    /// Returns database `index`, opening it if needed. The caller checks `index`
    /// against [`Config::max_dbs`]. Fails with [`Error::DbClosed`] after
    /// [`Databases::close`].
    pub fn open(&self, index: usize) -> Result<Arc<Database>> {
        // Held while opening, so two sessions cannot open the same directory.
        let mut open = lock(&self.shared.open);
        if self.shared.closing.load(Ordering::SeqCst) {
            return Err(Error::DbClosed);
        }
        if let Some(db) = open.get(&index) {
            return Ok(Arc::clone(db));
        }

        let options = match &self.shared.data_dir {
            Some(dir) => {
                let dir = dir.join(name(index));
                // As Go Badger does. badger-rs would let other users read the data.
                DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
                Options::new(dir)
            }
            None => Options::new("").with_in_memory(true),
        };
        let db = Arc::new(Database {
            db: DB::open(options)?,
        });
        open.insert(index, Arc::clone(&db));
        Ok(db)
    }

    /// Stops GC, waiting for a running one, and closes every database. Errors are
    /// logged. Call it once no session uses a database: one still in use closes
    /// only when its last user drops it.
    pub fn close(&self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        // Held to the end, so a second caller also returns only once all is closed.
        let mut gc = lock(&self.gc);
        if let Some(gc) = gc.take() {
            gc.stop();
        }

        let open = std::mem::take(&mut *lock(&self.shared.open));
        for (index, db) in open {
            let name = name(index);
            log::info!(target: LOG, "Closing database '{name}'");
            match Arc::try_unwrap(db) {
                Ok(db) => {
                    if let Err(e) = db.db.close() {
                        log::error!(target: LOG, "Cannot close database '{name}': {e}");
                    }
                }
                Err(_) => log::warn!(target: LOG, "Database '{name}' is still in use"),
            }
        }
    }
}

impl Drop for Databases {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn run_gc(&self) {
        // Iterate a copy, so `open` is not blocked while GC runs.
        let snapshot = lock(&self.open).clone();
        for (index, db) in snapshot {
            if self.closing.load(Ordering::SeqCst) {
                return;
            }
            let name = name(index);
            log::info!(target: LOG, "Running GC on database '{name}'...");
            match db.db.run_value_log_gc(GC_DISCARD_RATIO) {
                Ok(()) => {}
                Err(e) if matches!(e.root(), Error::NoRewrite) => {
                    log::info!(target: LOG, "Database '{name}' needs no GC");
                }
                Err(e) => log::warn!(target: LOG, "GC on database '{name}' failed: {e}"),
            }
        }
    }
}

impl GcThread {
    fn start(shared: Arc<Shared>, period: Duration) -> io::Result<Self> {
        let (stop, stopped) = mpsc::channel();
        let thread = thread::Builder::new().name("gc".into()).spawn(move || {
            while stopped.recv_timeout(period) == Err(RecvTimeoutError::Timeout) {
                shared.run_gc();
            }
        })?;
        log::info!(target: LOG, "GC runs every {period:?}");
        Ok(GcThread { stop, thread })
    }

    fn stop(self) {
        drop(self.stop);
        if self.thread.join().is_err() {
            log::error!(target: LOG, "The GC thread panicked");
        }
    }
}

/// The directory name of a database, the same as in the Go server.
fn name(index: usize) -> String {
    format!("db{index}")
}

/// Locks `mutex` even if another thread panicked while holding it: nothing here
/// leaves the data half changed, and one panic must not disable every session.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_ends_the_gc_thread() {
        let tmp = tempfile::tempdir().unwrap();
        let dbs = Databases::new(&Config {
            data_dir: tmp.path().into(),
            in_memory: false,
            gc_period: Duration::from_millis(1),
            ..Config::default()
        })
        .unwrap();
        dbs.open(0).unwrap();
        // The thread holds the other reference for as long as it lives.
        assert_eq!(Arc::strong_count(&dbs.shared), 2);

        dbs.close();

        assert_eq!(Arc::strong_count(&dbs.shared), 1);
    }
}
