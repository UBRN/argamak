//! Argamak: a middle layer between a car and its clients. It reads cars, and changes settings in its
//! simulator only.
//!
//! The layers point one way, and a test keeps them so:
//!
//! ```text
//! app (command line, MCP, web page) -> read, change -> car -> link
//! ```
//!
//! `knowledge` (what is known about cars) and `store` (what is kept on disk) are used from above and
//! know nothing about links. `common` holds words that every layer shares.

// No input may crash the program: whatever can go wrong is an error with a reason, and none is
// dropped without a word. Where arithmetic is proven safe, `expect` says why; tests/layers.rs finds
// every other exception.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::exit,
        clippy::expect_used,
        clippy::get_unwrap,
        clippy::indexing_slicing,
        clippy::let_underscore_must_use,
        clippy::panic,
        clippy::panic_in_result_fn,
        clippy::print_stderr,
        clippy::print_stdout,
        clippy::string_slice,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::unused_result_ok,
        clippy::unwrap_in_result,
        clippy::unwrap_used
    )
)]

// In a web page there is only reading: what plans and applies changes and what is kept on disk stay out.
pub mod app;
pub mod car;
#[cfg(not(target_family = "wasm"))]
pub mod change;
pub mod common;
pub mod knowledge;
pub mod link;
pub mod read;
#[cfg(not(target_family = "wasm"))]
pub mod store;
