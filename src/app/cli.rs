//! The `argamak` command line: checks the arguments, runs one operation, prints one result.

use super::args::{Cli, Command};
use super::{Start, change_text, changing, mcp, text};
use crate::car::Config;
use crate::common::{Source, clean};
use crate::knowledge;
use crate::link::Target;
use crate::read;
use clap::Parser;
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;

fn target(cli: &Cli) -> Target {
    match (&cli.port, &cli.ble) {
        (Some(path), _) => Target::Serial {
            path: path.clone(),
            speed: cli.baud,
        },
        (None, Some(name)) => Target::Ble { name: name.clone() },
        (None, None) => Target::Simulator {
            memory: store(cli).map(|store| store.join("simulator.json")),
        },
    }
}

/// Where argamak keeps its files.
fn store(cli: &Cli) -> Option<PathBuf> {
    let home = || std::env::home_dir().map(|home| home.join(".argamak"));
    cli.store.clone().or_else(home)
}

fn run(cli: Cli) -> Result<bool, String> {
    let store = store(&cli);
    let config = Config {
        target: target(&cli),
        profile: knowledge::load(&cli.profile)?,
        zones_dir: cli.zones_dir,
        definitions: cli.definitions,
    };
    let json = cli.json;
    match cli.command {
        Command::Profiles => print(json, &read::profiles(&config), text::profiles),
        Command::Ports { scan } => print(json, &read::ports(&config, scan)?, text::ports),
        Command::Status => print(
            json,
            &read::status(&config, config.target.open()?)?,
            text::status,
        ),
        Command::Dtc { module: None } => print(
            json,
            &read::faults(&config, config.target.open()?)?,
            text::faults,
        ),
        Command::Dtc {
            module: Some(module),
        } => {
            // Check the arguments before anything is opened.
            read::plan_faults(&config, &module)?;
            let faults = read::module_faults(&config, config.target.open()?, &module)?;
            print(json, &faults, text::module_faults)
        }
        Command::Identify {
            module,
            show_identity,
        } => {
            read::plan_identify(&config, &module)?;
            let found = read::identify(&config, config.target.open()?, &module, show_identity)?;
            print(json, &found, text::identified)
        }
        Command::Live { sensors, samples } => {
            // Check the arguments before anything is opened.
            read::plan_live(&sensors, samples)?;
            let live = read::live(&config, config.target.open()?, &sensors, samples)?;
            print(json, &live, text::live)
        }
        Command::Zones {
            module,
            zone,
            show_identity,
        } => {
            let plan = read::plan_zones(&config, &module, zone.as_deref())?;
            let zones = read::read_zones(&config, config.target.open()?, plan, show_identity)?;
            print(json, &zones, text::zones)
        }
        Command::Backup { module, out } => {
            config.profile.module(&module)?;
            let written = read::save_backup(&config, config.target.open()?, &module, &out)?;
            print(json, &written, text::written)
        }
        Command::Diff { first, second } => {
            let diff = read::diff(&first, &second, config.zones_dir.as_deref())?;
            print(json, &diff, text::diff)
        }
        Command::Plan {
            module,
            zone,
            setting,
            value,
        } => {
            let start = Start { config, store };
            let plan = changing::create_plan(start, &module, &zone, &setting, &value)?;
            print(json, &plan, change_text::plan)
        }
        Command::PlanRestore { module, zone, from } => {
            let plan = changing::plan_restore(Start { config, store }, &module, &zone, &from)?;
            print(json, &plan, change_text::plan)
        }
        Command::Apply { plan } => changing::apply(Start { config, store }, json, &plan),
        Command::Undo => changing::undo(Start { config, store }, json),
        Command::Restore { snapshot } => {
            changing::restore(Start { config, store }, json, snapshot.as_deref())
        }
        Command::Recover { accept } => changing::recover(Start { config, store }, json, &accept),
        Command::Report {
            car,
            year,
            adapter,
            module,
        } => {
            let about = read::About { car, year, adapter };
            // The report leaves out why the adapter could not be opened again; the person sees it.
            let mut opened = false;
            let mut open = || {
                let link = config.target.open();
                if let Some(reason) = link.as_ref().err().filter(|_| opened) {
                    eprintln!("not in the report: {}", clean(reason));
                }
                opened = true;
                link
            };
            let report = read::test_report(&config, about, &module, &mut open)?;
            eprintln!(
                "Read the text before you post it: no VIN, plate, serial number or name belongs in it. \
                 Argamak looks for a VIN only."
            );
            print(json, &report, text::report)
        }
        Command::Mcp => mcp::serve(Start { config, store }).map(|()| true),
    }
}

/// Prints a result. The flag says whether everything asked for was read.
pub(super) fn print<T: Serialize>(
    json: bool,
    value: &T,
    text: impl Fn(&T) -> (String, bool),
) -> Result<bool, String> {
    let (mut out, complete) = text(value);
    if json {
        out = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";
    }
    // A closed pipe, as with `| head`, is not a failure.
    let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
    Ok(complete)
}

/// The error as the MCP tools give it.
#[derive(Serialize)]
struct Failure<'a> {
    source: Source,
    error: &'a str,
}

/// Runs the program and gives its exit status.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    // Under `mcp`, stdout carries the protocol and nothing else.
    let json = cli.json && !matches!(cli.command, Command::Mcp);
    let source = target(&cli).source();
    match run(cli) {
        Ok(true) => ExitCode::SUCCESS,
        // Part of what was asked for could not be read; the output says which.
        // Not 2, which the argument parser uses for a usage mistake.
        Ok(false) => ExitCode::from(3),
        Err(error) => {
            let error = clean(&error);
            if json {
                let failure = Failure {
                    source,
                    error: &error,
                };
                let _ = print(true, &failure, |_| (String::new(), false));
            } else {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}
