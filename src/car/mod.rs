//! Talking to control units over one adapter: requests that passed the guard, replies that are
//! matched to them, and the session of one module.

mod change_request;
mod changing;
mod codes;
mod command;
mod config;
#[cfg(not(target_family = "wasm"))]
mod cover;
mod elm;
mod error;
mod frames;
mod guard;
mod module;
mod onboard;
#[cfg(not(target_family = "wasm"))]
mod recording;
mod reply;
mod seed_key;
mod sensors;
mod setup;

pub use change_request::{ChangeRequest, LONGEST_ZONE, TooLong};
pub use codes::{ModuleCode, decode_codes, decode_module_codes};
pub use command::{AtCommand, Command};
pub use config::{Config, silent_car, start};
pub use elm::{Answers, Elm};
pub use error::ElmError;
pub use frames::{Replies, parse_reply};
pub use guard::{FAULT_MASK, Refused, Request};
pub use module::{Closed, ENGINE, Raw, Session, Unread};
pub use onboard::{Readiness, TestResult, code_of_frame, info, readiness, test_results};
#[cfg(not(target_family = "wasm"))]
pub use recording::Recording;
pub use reply::match_reply;
pub use sensors::{SENSORS, Sensor, bitmap_has, sensor, value_of};

/// Silent requests in a row after which the rest is not tried.
pub const GIVE_UP_AFTER: u32 = 5;
