use std::error::Error;
use std::io::Write;
use std::process::ExitCode;

use honey_badger::config::Config;
use honey_badger::{logger, version};

const USAGE: &str = "\
usage: hb [-version]

Configured with environment variables:
  HB_PORT       port to listen on (default 18950)
  HB_DATA_DIR   data directory (default \"data\")
  HB_DB_IN_MEM  \"false\" stores databases on disk (default \"true\")";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        // Go's flag package accepts one or two dashes.
        return match arg.to_str() {
            Some("-version" | "--version") => {
                println!("{}", version());
                ExitCode::SUCCESS
            }
            Some("-h" | "--h" | "-help" | "--help") => {
                println!("{USAGE}");
                ExitCode::SUCCESS
            }
            _ => {
                print_error(&format!("unknown argument: {}\n{USAGE}", arg.display()));
                ExitCode::from(2)
            }
        };
    }

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            print_error(&format!("hb: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// Like `eprintln!`, which panics if stderr cannot be written.
fn print_error(message: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{message}");
}

fn run() -> Result<(), Box<dyn Error>> {
    logger::init()?;
    let config = Config::from_env();
    config
        .create_data_dir()
        .map_err(|e| format!("cannot create data directory {:?}: {e}", config.data_dir))?;

    // Phase 4 of PLAN.md starts the server here.
    Err("the server is not implemented yet".into())
}
