//! Argamak: a middle layer between a car and its clients. It reads cars, and changes settings in its
//! simulator only.
//!
//! The layers point one way, and a test keeps them so:
//!
//! ```text
//! app (command line, MCP) -> read, change -> car -> link
//! ```
//!
//! `knowledge` (what is known about cars) and `store` (what is kept on disk) are used from above and
//! know nothing about links. `common` holds words that every layer shares.

pub mod app;
pub mod car;
pub mod change;
pub mod common;
pub mod knowledge;
pub mod link;
pub mod read;
pub mod store;
