//! The `argamak` command line: checks the arguments, runs one operation, prints one result.

use super::args::{Cli, Command, Headunit};
use super::terminal::aside;
use super::{Start, change_text, changing, headunit_text, mcp, safety_units, text};
use crate::car::{Config, Recording};
use crate::common::{clean, new_private_file, write_again};
use crate::knowledge;
use crate::link::{Target, Transport};
use crate::read;
use clap::Parser;
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::slice;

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

/// Whether a command talks to an adapter and only reads.
fn reads_a_car(command: &Command) -> bool {
    matches!(
        command,
        Command::Status
            | Command::Dtc { .. }
            | Command::Live { .. }
            | Command::Identify { .. }
            | Command::Zones { .. }
            | Command::Backup { .. }
            | Command::Report { .. }
            | Command::FullRead { .. }
    )
}

/// The units that a command reads by their names.
fn units_read(command: &Command) -> &[String] {
    match command {
        Command::Identify { module, .. }
        | Command::Zones { module, .. }
        | Command::Backup { module, .. }
        | Command::Dtc {
            module: Some(module),
        } => slice::from_ref(module),
        Command::Report { module, .. } | Command::FullRead { module, .. } => module,
        _ => &[],
    }
}

/// Takes over which units may be asked in their extended session. Each has to be one that this command
/// reads: a yes for another unit is a mistake that a person has to see.
fn allow_special_sessions(cli: &Cli, config: &mut Config) -> Result<(), String> {
    for unit in &cli.special_session {
        let failed = |reason: String| format!("--special-session: {reason}");
        config.allow_special_session(unit).map_err(failed)?;
        let read = units_read(&cli.command);
        if !read.iter().any(|name| name.eq_ignore_ascii_case(unit)) {
            return Err(failed(format!(
                "this command does not read {unit} as a unit of its own. The option is for identify, \
                 zones, backup, dtc --module, report and full-read, and names a unit that they read"
            )));
        }
    }
    Ok(())
}

/// The way to the chosen adapter, and the recording of what goes over it when one was asked for.
struct Links {
    config: Config,
    record: Option<PathBuf>,
    recording: Option<Recording>,
    /// The adapter that this command began with.
    adapter: Option<String>,
}

impl Links {
    /// Opens the adapter. The file is made first, so that a wrong name for it is found before that.
    fn open(&mut self) -> Result<Box<dyn Transport>, String> {
        if let (Some(path), None) = (&self.record, &self.recording) {
            self.recording = Some(Recording::create(path, &self.config)?);
        }
        let link = self.config.target.open_again(&mut self.adapter);
        match (&self.recording, link) {
            (Some(recording), Ok(link)) => Ok(recording.wrap(link)),
            (Some(recording), Err(reason)) => {
                recording.not_opened(&self.config.target, &reason);
                Err(reason)
            }
            (None, link) => link,
        }
    }

    /// Says where the recording is. One that is not whole makes the command incomplete.
    fn finish(self, done: Result<bool, String>) -> Result<bool, String> {
        let (Some(path), Some(recording)) = (self.record, self.recording) else {
            return done;
        };
        let path = clean(&path.display().to_string());
        let whole = recording.finish();
        aside(&match &whole {
            Ok(()) => format!(
                "recorded in {path}, without the VIN, serial numbers and settings. Read it before you \
                 share it\n"
            ),
            Err(reason) => format!("{path}: {reason}\n"),
        });
        done.map(|complete| complete && whole.is_ok())
    }
}

fn run(cli: Cli) -> Result<bool, String> {
    if cli.record.is_some() && !reads_a_car(&cli.command) {
        return Err(
            "--record is for the commands that read a car: status, dtc, live, identify, zones, backup, \
             report and full-read"
                .into(),
        );
    }
    let mut config = Config {
        target: target(&cli),
        profile: knowledge::load(&cli.profile)?,
        zones_dir: cli.zones_dir.clone(),
        definitions: cli.definitions.clone(),
        special_session: BTreeSet::new(),
    };
    allow_special_sessions(&cli, &mut config)?;
    let mut links = Links {
        config: config.clone(),
        record: cli.record.clone(),
        recording: None,
        adapter: None,
    };
    let done = perform(cli, config, &mut links);
    links.finish(done)
}

/// Checks the arguments of one command and carries it out.
fn perform(cli: Cli, config: Config, links: &mut Links) -> Result<bool, String> {
    let store = store(&cli);
    let json = cli.json;
    match cli.command {
        Command::Profiles => print(json, &read::profiles(&config)?, text::profiles),
        Command::Ports { scan } => print(json, &read::ports(&config, scan)?, text::ports),
        Command::Status => print(json, &read::status(&config, links.open()?)?, text::status),
        Command::Dtc { module: None } => {
            print(json, &read::faults(&config, links.open()?)?, text::faults)
        }
        Command::Dtc {
            module: Some(module),
        } => {
            // Check the arguments before anything is opened.
            read::plan_faults(&config, &module)?;
            safety_units::announce(&config, std::slice::from_ref(&module));
            let faults = read::module_faults(&config, links.open()?, &module)?;
            print(json, &faults, text::module_faults)
        }
        Command::Identify {
            module,
            show_identity,
        } => {
            read::plan_identify(&config, &module)?;
            let found = read::identify(&config, links.open()?, &module, show_identity)?;
            print(json, &found, text::identified)
        }
        Command::Live { sensors, samples } => {
            // Check the arguments before anything is opened.
            read::plan_live(&sensors, samples)?;
            let live = read::live(&config, links.open()?, &sensors, samples)?;
            print(json, &live, text::live)
        }
        Command::Zones {
            module,
            zone,
            show_identity,
        } => {
            let plan = read::plan_zones(&config, &module, zone.as_deref())?;
            let zones = read::read_zones(&config, links.open()?, plan, show_identity)?;
            print(json, &zones, text::zones)
        }
        Command::Backup { module, out } => {
            config.profile.module(&module)?;
            let written = read::save_backup(&config, links.open()?, &module, &out)?;
            print(json, &written, text::written)
        }
        Command::Diff { first, second } => {
            let diff = read::diff(&first, &second, config.zones_dir.as_deref())?;
            print(json, &diff, text::diff)
        }
        Command::Headunit {
            action: Headunit::Collect,
        } => {
            // A shell text, to be saved as it is: there is no JSON form of it.
            let script = read::headunit::collect_text(&config)?;
            print(false, &script, |script| ((*script).to_owned(), true))
        }
        Command::Headunit {
            action: Headunit::Check { file, unit },
        } => {
            let result = read::headunit::check_report(&config, &file, unit.as_deref())?;
            print(json, &result, headunit_text::head_unit)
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
        Command::FullRead { out, module } => {
            let read = keep_everything(&config, links, &module, &out)?;
            print(json, &read, text::full)
        }
        Command::Report {
            car,
            year,
            adapter,
            module,
        } => {
            let about = read::About { car, year, adapter };
            safety_units::announce(&config, &module);
            // The report leaves out why the adapter could not be opened again; the person sees it.
            let mut opened = false;
            let mut open = || {
                let link = links.open();
                if let Some(reason) = link.as_ref().err().filter(|_| opened) {
                    aside(&format!("not in the report: {}\n", clean(reason)));
                }
                opened = true;
                link
            };
            let report = read::test_report(&config, about, &module, &mut open)?;
            aside(
                "Read the text before you post it: no VIN, plate, serial number or name belongs in it. \
                 Argamak looks for a VIN only.\n",
            );
            print(json, &report, text::report)
        }
        Command::Mcp => mcp::serve(Start { config, store }).map(|()| true),
    }
}

/// The full reading goes into the file. What is given back says how it went, and nothing about the car.
fn keep_everything(
    config: &Config,
    links: &mut Links,
    modules: &[String],
    path: &Path,
) -> Result<read::FullSummary, String> {
    // Checked before the file is made, and the file before anything is opened.
    for name in modules {
        config.profile.module(name)?;
    }
    new_private_file(path, "full reading")?;
    safety_units::announce(config, modules);
    let mut keep = |full: &read::FullRead| {
        let text = serde_json::to_string_pretty(full).map_err(|e| e.to_string())? + "\n";
        write_again(path, &text).map_err(|e| {
            format!(
                "the full reading could not be written: {e}. Nothing more was asked; {} has what was read before",
                path.display()
            )
        })
    };
    let mut opened = false;
    let mut open = || links.open().inspect(|_| opened = true);
    let full = read::full_read(config, modules, &mut open, &mut keep).map_err(|reason| {
        if opened {
            return reason;
        }
        // Nothing was read, so the name is free for the next try.
        match std::fs::remove_file(path) {
            Ok(()) => reason,
            Err(e) => format!(
                "{reason}. {} is empty and could not be removed: {e}",
                path.display()
            ),
        }
    })?;
    aside(
        "The file holds the VIN, serial numbers and settings. Keep it for yourself; `argamak report` \
         writes a text that can be shared.\n",
    );
    Ok(full.summary(path))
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
    let mut stdout = std::io::stdout();
    let printed = stdout
        .write_all(out.as_bytes())
        .and_then(|()| stdout.flush());
    received(printed)?;
    Ok(complete)
}

/// Whether the result reached whoever wanted it. A closed pipe, as with `| head`, is not a failure: the
/// reader had enough.
fn received(printed: io::Result<()>) -> Result<(), String> {
    match printed {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(format!(
            "the result could not be written: {e}. What was asked for was done, but the output is not \
             whole"
        )),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Runs the command. A mistake in the program itself ends as an error like any other: nothing more is
/// sent, because the connection is dropped on the way out and dropping one sends nothing to the car.
fn guarded(command: impl FnOnce() -> Result<bool, String>) -> Result<bool, String> {
    panic::catch_unwind(AssertUnwindSafe(command)).unwrap_or_else(|_| {
        Err(
            "argamak stopped because of a mistake in the program, not in the car. Nothing more was sent. \
             If a change of a setting was under way, run `argamak recover`; it finds out how that ended. \
             Please report this with the place named above"
                .into(),
        )
    })
}

/// Says where the program broke. What it was working on is left out: that can be data from the car.
fn name_the_place_of_a_mistake() {
    panic::set_hook(Box::new(|broken| {
        let place = broken.location().map(ToString::to_string);
        let place = place.unwrap_or_else(|| "an unknown place".into());
        let version = env!("CARGO_PKG_VERSION");
        aside(&format!("mistake in argamak {version} at {place}\n"));
    }));
}

/// The error as the MCP tools give it.
#[derive(Serialize)]
struct Failure<'a> {
    /// "simulator" or "vehicle", or "file" for a command about a file of a person.
    source: &'a str,
    error: &'a str,
}

/// Runs the program and gives its exit status.
pub fn main() -> ExitCode {
    name_the_place_of_a_mistake();
    let cli = Cli::parse();
    // Under `mcp`, stdout carries the protocol and nothing else.
    let json = cli.json && !matches!(cli.command, Command::Mcp);
    let source = match cli.command {
        Command::Headunit { .. } => "file",
        _ => target(&cli).source().word(),
    };
    match guarded(|| run(cli)) {
        Ok(true) => ExitCode::SUCCESS,
        // Part of what was asked for could not be read; the output says which.
        // Not 2, which the argument parser uses for a usage mistake.
        Ok(false) => ExitCode::from(3),
        Err(error) => {
            let error = clean(&error);
            let failure = Failure {
                source,
                error: &error,
            };
            // Where the JSON cannot be written, a person is told in words.
            if !json || print(true, &failure, |_| (String::new(), false)).is_err() {
                aside(&format!("error: {error}\n"));
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_in_the_program_is_an_error_that_quotes_nothing() {
        let error = guarded(|| panic!("SECRET")).unwrap_err();
        assert!(
            error.contains("recover") && !error.contains("SECRET"),
            "{error}"
        );
        assert_eq!(guarded(|| Ok(true)), Ok(true));
    }

    #[test]
    fn a_result_that_was_not_written_is_no_success() {
        assert!(received(Ok(())).is_ok());
        assert!(received(Err(io::ErrorKind::BrokenPipe.into())).is_ok());
        assert!(received(Err(io::ErrorKind::StorageFull.into())).is_err());
    }
}
