//! Configuration, read only from environment variables.

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::Duration;

pub const ENV_PORT: &str = "HB_PORT";
pub const ENV_DATA_DIR: &str = "HB_DATA_DIR";
pub const ENV_DB_IN_MEM: &str = "HB_DB_IN_MEM";

const DEFAULT_PORT: u16 = 18950;
const MIN_PORT: u16 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub port: u16,
    pub data_dir: PathBuf,
    /// Keep databases in memory only.
    pub in_memory: bool,
    /// How many databases `SELECT` can choose from.
    pub max_dbs: usize,
    pub gc_period: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: DEFAULT_PORT,
            data_dir: PathBuf::from("data"),
            in_memory: true,
            max_dbs: 16,
            gc_period: Duration::from_secs(60 * 60),
        }
    }
}

impl Config {
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    /// Reads the variables through `lookup`, so tests need not change the
    /// process environment. Empty values count as unset.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<OsString>) -> Self {
        let get = |name| lookup(name).filter(|value| !value.is_empty());
        let mut config = Config::default();

        if let Some(value) = get(ENV_PORT) {
            match value.to_str().and_then(|v| v.parse().ok()) {
                Some(port) if port >= MIN_PORT => config.port = port,
                _ => log::warn!(
                    "{ENV_PORT}={value:?} is not a port between {MIN_PORT} and {}, using {DEFAULT_PORT}",
                    u16::MAX
                ),
            }
        }
        if let Some(dir) = get(ENV_DATA_DIR) {
            config.data_dir = dir.into();
        }
        // Anything but "false" keeps the default, like the Go server.
        if let Some(value) = get(ENV_DB_IN_MEM) {
            config.in_memory = !value.to_string_lossy().trim().eq_ignore_ascii_case("false");
        }
        config
    }

    /// Creates the data directory and its parents if missing.
    pub fn create_data_dir(&self) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o750)
            .create(&self.data_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn config(vars: &[(&str, &str)]) -> Config {
        Config::from_lookup(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.into())
        })
    }

    #[test]
    fn uses_defaults_when_unset_or_empty() {
        assert_eq!(config(&[]), Config::default());
        assert_eq!(
            config(&[(ENV_PORT, ""), (ENV_DATA_DIR, ""), (ENV_DB_IN_MEM, "")]),
            Config::default()
        );
    }

    #[test]
    fn reads_every_variable() {
        let config = config(&[
            (ENV_PORT, "7000"),
            (ENV_DATA_DIR, "/x/y"),
            (ENV_DB_IN_MEM, "false"),
        ]);

        assert_eq!(config.port, 7000);
        assert_eq!(config.data_dir, PathBuf::from("/x/y"));
        assert!(!config.in_memory);
    }

    #[test]
    fn accepts_only_unprivileged_ports() {
        for (value, port) in [("1024", 1024), ("65535", 65535)] {
            assert_eq!(config(&[(ENV_PORT, value)]).port, port);
        }
        // Go truncates to 16 bits, so 72536 would become port 7000 there.
        for value in ["0", "1023", "65536", "72536", "-1", "abc"] {
            assert_eq!(config(&[(ENV_PORT, value)]).port, DEFAULT_PORT, "{value}");
        }
    }

    #[test]
    fn only_false_enables_persistence() {
        for value in ["false", "FALSE", " False "] {
            assert!(!config(&[(ENV_DB_IN_MEM, value)]).in_memory, "{value:?}");
        }
        for value in ["true", "0", "no"] {
            assert!(config(&[(ENV_DB_IN_MEM, value)]).in_memory, "{value:?}");
        }
    }

    #[test]
    fn creates_data_dir_writable_by_owner() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: tmp.path().join("nested").join("data"),
            ..Config::default()
        };

        config.create_data_dir().unwrap();
        config
            .create_data_dir()
            .expect("an existing directory is fine");

        let mode = config.data_dir.metadata().unwrap().permissions().mode();
        // The umask may remove more, but never the owner's access.
        assert_eq!(mode & 0o700, 0o700, "{mode:o}");
        assert_eq!(mode & 0o027, 0, "{mode:o}");
        std::fs::create_dir(config.data_dir.join("db0")).unwrap();
    }
}
