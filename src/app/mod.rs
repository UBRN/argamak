//! The programs people and assistants use: the command line, the MCP server and the web page. All call
//! the same operations and give the same results.

/// Adds one line to a text. A string always takes it, so there is no result to lose.
#[cfg(not(target_family = "wasm"))]
macro_rules! say {
    ($out:expr, $($text:tt)*) => {{
        $out.push_str(&format!($($text)*));
        $out.push('\n');
    }};
}

#[cfg(not(target_family = "wasm"))]
mod args;
#[cfg(not(target_family = "wasm"))]
mod change_text;
#[cfg(not(target_family = "wasm"))]
mod changing;
#[cfg(not(target_family = "wasm"))]
pub mod cli;
#[cfg(not(target_family = "wasm"))]
mod headunit_text;
#[cfg(not(target_family = "wasm"))]
mod mcp;
pub mod page;
#[cfg(not(target_family = "wasm"))]
mod safety_units;
#[cfg(not(target_family = "wasm"))]
mod terminal;
#[cfg(not(target_family = "wasm"))]
mod text;

#[cfg(not(target_family = "wasm"))]
use crate::car::Config;
#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;

/// What the program was started with. Nobody can change it later, least of all an MCP client.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
struct Start {
    config: Config,
    /// Where snapshots, the journal and plans are kept; `None` when no place is known.
    store: Option<PathBuf>,
}
