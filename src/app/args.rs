//! The arguments of the command line.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// Read-only access to a car. Without --port or --ble the target is a built-in
/// simulator.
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
    /// Print JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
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
