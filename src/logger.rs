//! Writes log records to stderr as `2026/12/23 20:15:00 server INFO: message`,
//! the format of the Go server.

use std::io::{self, Write};

use log::{Level, LevelFilter, Log, Metadata, Record, SetLoggerError};

struct Logger;

/// Installs the logger. Call once, before anything logs.
pub fn init() -> Result<(), SetLoggerError> {
    log::set_logger(&Logger)?;
    log::set_max_level(LevelFilter::Info);
    Ok(())
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let now = jiff::ZonedDateTime::now().strftime("%Y/%m/%d %H:%M:%S");
            // Not `eprintln!`: it panics if stderr cannot be written (a full disk, say).
            let _ = writeln!(io::stderr().lock(), "{now} {}", format_record(record));
        }
    }

    fn flush(&self) {}
}

fn format_record(record: &Record<'_>) -> String {
    format!(
        "{} {}: {}",
        source(record.target()),
        record.level(),
        record.args()
    )
}

/// The name shown for a log target: `server` for `honey_badger::server`, and
/// `badger` for anything in the badger crate.
fn source(target: &str) -> &str {
    let path = target.strip_prefix("honey_badger::").unwrap_or(target);
    path.split("::").next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_source() {
        assert_eq!(source("honey_badger::server"), "server");
        assert_eq!(source("badger::db"), "badger");
        assert_eq!(source("hb"), "hb");
    }

    #[test]
    fn formats_like_the_go_server() {
        let record = Record::builder()
            .level(Level::Warn)
            .target("badger::vlog")
            .args(format_args!("careful"))
            .build();

        assert_eq!(format_record(&record), "badger WARN: careful");
    }
}
