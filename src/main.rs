use std::error::Error;
use std::process::ExitCode;

use honey_badger::config::Config;
use honey_badger::{logger, version};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        // The Go server takes `-version`; its flag package accepts both forms.
        if arg == "-version" || arg == "--version" {
            println!("{}", version());
            return ExitCode::SUCCESS;
        }
        eprintln!("unknown argument: {}\nusage: hb [-version]", arg.display());
        return ExitCode::from(2);
    }

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hb: {e}");
            ExitCode::FAILURE
        }
    }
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
