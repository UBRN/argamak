//! The `argamak` command line.

use argamak::backup::{self, Diff, Written};
use argamak::ops::{
    self, Config, Faults, Identified, Live, ModuleFaults, Ports, Profiles, Source, Status, Zones,
};
use argamak::zones::clean;
use argamak::{mcp, profile};
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

/// Read-only access to a car. Without --port or --ble the target is a built-in
/// simulator.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Serial port of an ELM327 adapter, such as /dev/cu.X
    #[arg(long, global = true)]
    port: Option<String>,
    /// Name of a Bluetooth LE adapter, such as IOS-Vlink
    #[arg(long, global = true, conflicts_with = "port")]
    ble: Option<String>,
    /// Name the kind of a module that comes in several (BSI2010, RCC, NAC, ...)
    #[arg(long, global = true)]
    definitions: Option<String>,
    /// Car profile
    #[arg(long, global = true, default_value = "generic-obd")]
    profile: String,
    /// Directory with PyPSADiag zone definitions
    #[arg(long, global = true, env = "ARGAMAK_ZONES_DIR")]
    zones_dir: Option<PathBuf>,
    /// Print JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Car profiles and their status
    Profiles,
    /// Serial ports (list only)
    Ports {
        /// Also look for Bluetooth LE adapters in range; connects to none
        #[arg(long)]
        scan: bool,
    },
    /// Adapter, voltage and whether the car answers
    Status,
    /// Stored, pending and permanent fault codes
    Dtc {
        /// Read the codes of this one module of the profile instead
        #[arg(long)]
        module: Option<String>,
    },
    /// Identify one module
    Identify {
        module: String,
        /// Show serial numbers and other identity data
        #[arg(long)]
        show_identity: bool,
    },
    /// Live values with minimum, maximum and mean
    Live {
        /// Sensor names; all of them when none is given
        sensors: Vec<String>,
        /// Readings per sensor
        #[arg(long, default_value_t = 1)]
        samples: u32,
    },
    /// Decode the zones of one module
    Zones {
        module: String,
        /// One zone id, four hex digits
        #[arg(long)]
        zone: Option<String>,
        /// Show the VIN and other identity data
        #[arg(long)]
        show_identity: bool,
    },
    /// Save all readable zones of a module to a new file
    Backup {
        module: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Compare two backups, without a car
    Diff { first: PathBuf, second: PathBuf },
    /// Serve MCP on stdio
    Mcp,
}

fn run(cli: Cli) -> Result<bool, String> {
    let config = Config {
        port: cli.port,
        ble: cli.ble,
        profile: profile::load(&cli.profile)?,
        zones_dir: cli.zones_dir,
        definitions: cli.definitions,
    };
    let json = cli.json;
    match cli.command {
        Command::Profiles => print(json, &ops::profiles(&config), profiles_text),
        Command::Ports { scan } => print(json, &ops::ports(&config, scan)?, ports_text),
        Command::Status => print(json, &ops::status(&config, config.open()?)?, status_text),
        Command::Dtc { module: None } => {
            print(json, &ops::faults(&config, config.open()?)?, faults_text)
        }
        Command::Dtc {
            module: Some(module),
        } => {
            // Check the arguments before anything is opened.
            ops::plan_faults(&config, &module)?;
            let faults = ops::module_faults(&config, config.open()?, &module)?;
            print(json, &faults, module_faults_text)
        }
        Command::Identify {
            module,
            show_identity,
        } => {
            ops::plan_identify(&config, &module)?;
            let found = ops::identify(&config, config.open()?, &module, show_identity)?;
            print(json, &found, identified_text)
        }
        Command::Live { sensors, samples } => {
            // Check the arguments before anything is opened.
            ops::plan_live(&sensors, samples)?;
            let live = ops::live(&config, config.open()?, &sensors, samples)?;
            print(json, &live, live_text)
        }
        Command::Zones {
            module,
            zone,
            show_identity,
        } => {
            let plan = ops::plan_zones(&config, &module, zone.as_deref())?;
            let zones = ops::read_zones(&config, config.open()?, plan, show_identity)?;
            print(json, &zones, zones_text)
        }
        Command::Backup { module, out } => {
            config.profile.module(&module)?;
            let written = backup::save(&config, config.open()?, &module, &out)?;
            print(json, &written, written_text)
        }
        Command::Diff { first, second } => {
            let diff = backup::diff(&first, &second, config.zones_dir.as_deref())?;
            print(json, &diff, diff_text)
        }
        Command::Mcp => mcp::serve(config).map(|()| true),
    }
}

/// Prints a result. The flag says whether everything asked for was read.
fn print<T: Serialize>(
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

fn notes(out: &mut String, notes: &[String]) {
    for note in notes {
        let _ = writeln!(out, "note: {}", clean(note));
    }
}

fn profiles_text(p: &Profiles) -> (String, bool) {
    let mut out = format!("source: {}\n", p.source.word());
    for profile in &p.profiles {
        let _ = writeln!(out, "{} ({}): {}", profile.id, profile.status, profile.name);
        let _ = writeln!(out, "  {}", profile.notes);
        for m in &profile.modules {
            let _ = writeln!(out, "  module {}: {}, {}/{}", m.name, m.label, m.tx, m.rx);
        }
    }
    (out, true)
}

fn ports_text(p: &Ports) -> (String, bool) {
    let mut out = format!("source: {}\n", p.source.word());
    if p.ports.is_empty() {
        out.push_str("no serial ports found\n");
    }
    for port in &p.ports {
        let _ = writeln!(out, "{}  {}", port.path, port.kind);
    }
    if let Some(adapters) = &p.bluetooth_le {
        if adapters.is_empty() {
            out.push_str("no Bluetooth LE adapters found\n");
        }
        for name in adapters {
            let _ = writeln!(out, "ble: {name}");
        }
    }
    (out, true)
}

fn status_text(s: &Status) -> (String, bool) {
    let mut out = format!("source: {}\nprofile: {}\n", s.source.word(), s.profile);
    if let Some(port) = &s.port {
        let _ = writeln!(out, "port: {}", clean(port));
    }
    let _ = writeln!(out, "adapter: {}", s.adapter);
    if !s.control_units.is_empty() {
        let _ = writeln!(out, "control units: {}", s.control_units.join(" "));
    }
    let _ = match (s.voltage, &s.voltage_reason) {
        (Some(volts), _) => writeln!(out, "voltage: {volts} V"),
        (None, reason) => writeln!(out, "voltage: ERROR {}", reason.as_deref().unwrap_or("")),
    };
    let _ = match &s.car_reason {
        None => writeln!(
            out,
            "car: answers ({})",
            s.protocol.as_deref().unwrap_or_default()
        ),
        Some(reason) => writeln!(out, "car: ERROR {reason}"),
    };
    notes(&mut out, &s.notes);
    (out, s.car_answers && s.voltage.is_some())
}

fn faults_text(f: &Faults) -> (String, bool) {
    let mut out = format!("source: {}\n", f.source.word());
    let lists = [
        ("stored", &f.stored),
        ("pending", &f.pending),
        ("permanent", &f.permanent),
    ];
    for (name, list) in lists {
        let reason = list.reason.as_deref().unwrap_or_default();
        let codes = list.codes.as_ref().map(|codes| codes.join(" "));
        let line = match codes {
            Some(codes) if list.ok && codes.is_empty() => "no codes".into(),
            Some(codes) if list.ok => codes,
            Some(codes) => format!("INCOMPLETE {codes} ({reason})"),
            None => format!("ERROR {reason}"),
        };
        let _ = writeln!(out, "{name}: {line}");
    }
    notes(&mut out, &f.notes);
    (out, lists.iter().all(|(_, list)| list.ok))
}

fn module_faults_text(f: &ModuleFaults) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, status mask {}\n",
        f.source.word(),
        f.profile,
        f.module,
        f.status_mask
    );
    let reason = f.reason.as_deref().unwrap_or_default();
    match &f.codes {
        None => {
            let _ = writeln!(out, "ERROR {reason}");
        }
        Some(codes) => {
            if f.ok && codes.is_empty() {
                out.push_str("no codes\n");
            }
            if !f.ok {
                let _ = writeln!(out, "INCOMPLETE ({reason})");
            }
            for code in codes {
                let flags: Vec<&str> = [(code.active, "active now"), (code.stored, "stored")]
                    .into_iter()
                    .filter_map(|(set, word)| set.then_some(word))
                    .collect();
                let flags = flags.join(", ");
                let _ = writeln!(out, "{}: {flags} (status {})", code.code, code.status);
            }
        }
    }
    notes(&mut out, &f.notes);
    (out, f.ok)
}

fn identified_text(i: &Identified) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}\n",
        i.source.word(),
        i.profile,
        i.module
    );
    for one in &i.identifiers {
        let reason = one.reason.as_deref().unwrap_or("");
        let _ = match &one.raw {
            Some(raw) => writeln!(out, "{}: {raw}", one.id),
            None if one.masked => writeln!(out, "{}: {reason} (--show-identity shows it)", one.id),
            None => writeln!(out, "{}: ERROR {reason}", one.id),
        };
    }
    if let Some(variant) = &i.variant {
        let _ = writeln!(out, "variant: {variant}");
    }
    if let Some(reason) = &i.variant_reason {
        let _ = writeln!(out, "variant: not identified: {reason}");
    }
    notes(&mut out, &i.notes);
    (out, i.complete && i.variant_reason.is_none())
}

fn live_text(l: &Live) -> (String, bool) {
    let mut out = format!("source: {}\n", l.source.word());
    for r in &l.readings {
        let reason = r.reason.as_deref().unwrap_or("");
        let unit = r.control_unit.as_deref().unwrap_or_default();
        let _ = match (r.min, r.mean, r.max) {
            (Some(min), Some(mean), Some(max)) => writeln!(
                out,
                "{} [{unit}]: mean {mean} {} (min {min}, max {max}, count {})",
                r.name, r.unit, r.count
            ),
            _ if r.state == "unsupported" => writeln!(out, "{}: unsupported", r.name),
            _ => writeln!(out, "{}: ERROR {reason}", r.name),
        };
        if r.count > 0 && r.failed > 0 {
            let _ = writeln!(out, "  {} readings failed: {reason}", r.failed);
        }
    }
    notes(&mut out, &l.notes);
    let complete = l
        .readings
        .iter()
        .all(|r| r.state != "error" && r.failed == 0);
    (out, complete)
}

fn shown(value: &argamak::zones::Decoded) -> String {
    match &value.decoded {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => format!("not decoded ({})", value.reason.as_deref().unwrap_or("")),
    }
}

fn zones_text(z: &Zones) -> (String, bool) {
    let mut out = format!(
        "source: {}\nprofile: {}, module: {}, session: {}\ndefinitions: {}, chosen by {}\n",
        z.source.word(),
        z.profile,
        z.module,
        z.session,
        clean(&z.definitions.file),
        z.definitions.chosen_by
    );
    for zone in &z.zones {
        let _ = write!(out, "{} {}", zone.zone, zone.name);
        if let Some(session) = zone.session {
            let _ = write!(out, " [{session}]");
        }
        out.push('\n');
        let reason = zone.reason.as_deref().unwrap_or("");
        if !zone.ok {
            let _ = writeln!(out, "  ERROR {reason}");
        } else if zone.masked {
            let _ = writeln!(out, "  {reason} (--show-identity shows it)");
        } else {
            let _ = writeln!(out, "  raw: {}", zone.raw.as_deref().unwrap_or(""));
            for field in &zone.fields {
                let _ = writeln!(out, "  {}: {}", field.name, shown(field));
            }
        }
    }
    notes(&mut out, &z.notes);
    (out, z.complete)
}

fn written_text(w: &Written) -> (String, bool) {
    let mut out = format!(
        "source: {}\nwritten: {}\ndefinitions: {}, chosen by {}\nzones saved: {}, failed: {}\n",
        w.source.word(),
        clean(&w.file.display().to_string()),
        clean(&w.definitions.file),
        w.definitions.chosen_by,
        w.saved,
        w.failed
    );
    for omitted in &w.omitted {
        let _ = writeln!(out, "omitted {}: {}", omitted.zone, omitted.reason);
    }
    notes(&mut out, &w.notes);
    (out, w.complete)
}

fn diff_text(d: &Diff) -> (String, bool) {
    let mut out = format!(
        "source: {} (first {} {}, second {} {})\n{} zones compared, {} changed\n",
        d.source,
        d.source_a.word(),
        d.time_a,
        d.source_b.word(),
        d.time_b,
        d.compared,
        d.changes.len()
    );
    for change in &d.changes {
        match &change.name {
            Some(name) => {
                let _ = writeln!(out, "{} {name}", change.zone);
            }
            None => {
                let _ = writeln!(out, "{}", change.zone);
            }
        }
        if change.masked {
            out.push_str("  changed (hidden: identity data)\n");
            continue;
        }
        let raw = |side: &Option<String>| side.clone().unwrap_or_default();
        let _ = writeln!(
            out,
            "  raw: {} -> {}",
            raw(&change.before),
            raw(&change.after)
        );
        for field in &change.fields {
            let (before, after) = (shown(&field.before), shown(&field.after));
            let _ = writeln!(out, "  {}: {before} -> {after}", field.name);
        }
    }
    for skipped in &d.not_compared {
        let _ = writeln!(out, "{} NOT COMPARED: {}", skipped.zone, skipped.reason);
    }
    if !d.never_saved.is_empty() {
        let zones = d.never_saved.join(", ");
        let _ = writeln!(out, "never saved, so not compared (identity data): {zones}");
    }
    notes(&mut out, &d.notes);
    (out, d.not_compared.is_empty())
}

/// The error as the MCP tools give it.
#[derive(Serialize)]
struct Failure<'a> {
    source: Source,
    error: &'a str,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Under `mcp`, stdout carries the protocol and nothing else.
    let json = cli.json && !matches!(cli.command, Command::Mcp);
    let source = match cli.port.as_ref().or(cli.ble.as_ref()) {
        Some(_) => Source::Vehicle,
        None => Source::Simulator,
    };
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
