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
mod extended;
mod fault_list;
mod frames;
mod guard;
mod listening;
mod memory;
mod module;
mod onboard;
mod question;
#[cfg(not(target_family = "wasm"))]
mod recording;
mod remains;
mod reply;
mod seed_key;
mod sensors;
mod setup;
mod stray;

pub use change_request::{ChangeRequest, LONGEST_ZONE, TooLong};
pub use codes::{ModuleCode, decode_codes, decode_module_codes};
pub use command::{AtCommand, Command};
pub use config::{Config, silent_car, start, start_in};
pub use elm::Elm;
pub use error::ElmError;
pub use fault_list::{
    BETWEEN_READINGS, Judged, MOST_OF_SAFETY, MOST_READINGS, Readings, module_list,
};
pub use frames::{Replies, parse_reply};
pub use guard::{FAULT_MASK, Refused, Request};
pub use memory::{Heard, Memory};
pub use module::{Closed, ENGINE, Raw, Session, Unread, taken_back};
pub use onboard::{
    Readiness, TestResult, VEHICLE_NUMBER, code_of_frame, info, is_vehicle_number, readiness,
    test_results,
};
pub use question::{Answers, Question};
#[cfg(not(target_family = "wasm"))]
pub use recording::Recording;
pub use reply::match_reply;
pub use sensors::{SENSORS, Sensor, bitmap_has, sensor, value_of};
pub use stray::{Stray, answered_again};

/// Silent requests in a row after which the rest is not tried.
pub const GIVE_UP_AFTER: u32 = 5;
