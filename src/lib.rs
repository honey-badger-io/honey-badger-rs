//! Honey Badger: a key/value database server that speaks RESP3. A Rust port of
//! <https://github.com/honey-badger-io/honey-badger>. See `PLAN.md`.

// Only these are tested. On Windows badger-rs also has no directory lock, so two
// servers could corrupt the same data.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("honey-badger supports only Linux and macOS");

pub mod config;
pub mod db;
pub mod logger;

/// The server version: `HB_VERSION` at build time, or `0.0.0`.
pub fn version() -> &'static str {
    match option_env!("HB_VERSION") {
        None | Some("") => "0.0.0",
        Some(version) => version,
    }
}
