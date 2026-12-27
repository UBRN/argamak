//! The arguments of the command line.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// Reads cars, and changes settings of a simulated one. Without --port or --ble
/// the target is the built-in simulator.
#[derive(Parser)]
#[command(version)]
pub struct Cli {
    /// Serial port of an ELM327 adapter, such as /dev/cu.X
    #[arg(long, global = true)]
    pub port: Option<String>,
    /// Speed of the serial port in bits per second, such as 115200; 38400 when left out
    #[arg(long, global = true, requires = "port")]
    pub baud: Option<u32>,
    /// Name of a Bluetooth LE adapter, such as IOS-Vlink
    #[arg(long, global = true, conflicts_with = "port")]
    pub ble: Option<String>,
    /// Name the kind of a module that comes in several (BSI2010, RCC, NAC, ...)
    #[arg(long, global = true)]
    pub definitions: Option<String>,
    /// Car profile
    #[arg(long, global = true, default_value = "generic-obd")]
    pub profile: String,
    /// Directory with PyPSADiag zone definitions
    #[arg(long, global = true, env = "ARGAMAK_ZONES_DIR")]
    pub zones_dir: Option<PathBuf>,
    /// Directory for snapshots, plans and the simulated car; ~/.argamak when left out
    #[arg(long, global = true, env = "ARGAMAK_STORE")]
    pub store: Option<PathBuf>,
    /// Also write the talk with the adapter to this new file; the VIN, serial numbers and settings are
    /// left out, fault codes and live values are not
    #[arg(long, global = true, value_name = "FILE")]
    pub record: Option<PathBuf>,
    /// Allow the extended diagnostic session of this one unit, for this command: some units give a part of
    /// their data only there. Ask the owner of the car first. Never for a safety unit. Can be
    /// repeated, all before or all behind the command
    #[arg(long, global = true, value_name = "UNIT")]
    pub special_session: Vec<String>,
    /// Print JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Car profiles and their status; the modules and settings of the one that
    /// --profile names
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
    /// Decode the zones of one module; needs --zones-dir
    Zones {
        module: String,
        /// One zone id, four hex digits
        #[arg(long)]
        zone: Option<String>,
        /// Show the VIN and other identity data
        #[arg(long)]
        show_identity: bool,
    },
    /// Save all readable zones of a module to a new file for comparing; needs
    /// --zones-dir
    Backup {
        module: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Compare two backups, without a car
    Diff { first: PathBuf, second: PathBuf },
    /// Head unit of a BMW or MINI: whether anything stands against CarPlay on it,
    /// from a report of the unit; no car and no adapter is used
    Headunit {
        #[command(subcommand)]
        action: Headunit,
    },
    /// Plan one change of one setting (simulator only); changes nothing
    Plan {
        module: String,
        /// Zone id, four hex digits
        zone: String,
        /// Name of the setting, as `profiles` shows it
        setting: String,
        value: String,
    },
    /// Plan to put one zone back as it was (simulator only); changes nothing
    PlanRestore {
        module: String,
        /// Zone id, four hex digits
        zone: String,
        /// Name of a snapshot; `restore` lists them
        #[arg(long)]
        from: String,
    },
    /// Apply a plan (simulator only, a person at a terminal)
    Apply {
        /// Name of the plan, as `plan` printed it
        plan: String,
    },
    /// Take the last change back (simulator only, a person at a terminal). When
    /// that was an undo, it is made again; `restore` goes further back
    Undo,
    /// Put a unit back as it is in a snapshot, zone by zone (simulator only, a
    /// person at a terminal). Without a name: list the snapshots
    Restore {
        /// Name of a snapshot
        snapshot: Option<String>,
    },
    /// Find out how an interrupted change ended, by reading (simulator only, a
    /// person at a terminal)
    Recover {
        /// Another zone that may differ, because you looked at it; can be repeated
        #[arg(long, value_name = "ZONE")]
        accept: Vec<String>,
    },
    /// Read everything the car gives into a new file that only you can read: the VIN and serial numbers,
    /// fault codes, freeze frame, self-tests, all live values, and the modules you name. Do not share
    /// the file; `report` is made for that
    FullRead {
        /// The new file, such as full.json
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// Also read this module of the profile; can be repeated
        #[arg(long)]
        module: Vec<String>,
    },
    /// Try the standard codes and values, and the named modules, and write a short
    /// text about this car for a public test report, without identity data
    Report {
        /// Make and model, without a VIN or a plate
        #[arg(long)]
        car: Option<String>,
        /// Model year
        #[arg(long)]
        year: Option<u16>,
        /// Name of the adapter, as printed on it
        #[arg(long)]
        adapter: Option<String>,
        /// Also ask this module of the profile; can be repeated
        #[arg(long)]
        module: Vec<String>,
    },
    /// Serve MCP on stdio
    Mcp,
}

#[derive(Subcommand)]
pub enum Headunit {
    /// Print the shell text that collects the report; you run it on the head unit
    Collect,
    /// Judge a report that the text printed
    Check {
        file: PathBuf,
        /// Name of the head unit, as a diagnostic tool shows it
        #[arg(long)]
        unit: Option<String>,
    },
}
