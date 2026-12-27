//! The programs people and assistants use: the command line and the MCP server. Both call the same
//! operations and give the same results.

/// Adds one line to a text. A string always takes it, so there is no result to lose.
macro_rules! say {
    ($out:expr, $($text:tt)*) => {{
        $out.push_str(&format!($($text)*));
        $out.push('\n');
    }};
}

mod args;
mod change_text;
mod changing;
pub mod cli;
mod headunit_text;
mod mcp;
mod terminal;
mod text;

use crate::car::Config;
use std::path::PathBuf;

/// What the program was started with. Nobody can change it later, least of all an MCP client.
#[derive(Clone)]
struct Start {
    config: Config,
    /// Where snapshots, the journal and plans are kept; `None` when no place is known.
    store: Option<PathBuf>,
}
