//! Everything a client can read. Each operation takes what the person chose and an open link, and gives
//! a result that says where it came from and what is missing.

#[cfg(not(target_family = "wasm"))]
mod backup;
mod choice;
#[cfg(not(target_family = "wasm"))]
mod diff;
mod faults;
mod full;
#[cfg(not(target_family = "wasm"))]
pub mod headunit;
mod identify;
mod live;
mod module_faults;
#[cfg(not(target_family = "wasm"))]
mod ports;
mod report;
mod standard;
mod status;
mod zones;

#[cfg(not(target_family = "wasm"))]
pub use backup::{Written, save_backup};
pub use choice::{Definitions, Limit, ZonePlan, plan_zones};
#[cfg(not(target_family = "wasm"))]
pub use diff::{Change, Diff, FieldChange, NotCompared, diff};
pub use faults::{CodeList, Faults, SEEN_ONCE, faults};
pub use full::{FullRead, FullSummary, full_read};
pub use identify::{Identified, Identifier, identify, plan_identify};
pub use live::{Live, MAX_SAMPLES, Reading, live, live_until, plan_live, sensor_names};
pub use module_faults::{ModuleFaults, module_faults, plan_faults};
#[cfg(not(target_family = "wasm"))]
pub use ports::{Family, Port, Ports, Profiles, ports, profiles};
pub use report::{About, Check, TestReport, test_report};
pub use status::{Status, status};
pub use zones::{ZoneReading, Zones, read_zones};

/// Asked between the requests of a long read; a reason ends it.
pub type Stop = Box<dyn Fn() -> Option<&'static str>>;
