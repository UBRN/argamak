//! Words and formats that every layer shares. Nothing here knows about cars or links.

mod clock;
mod files;
mod source;
mod text;
mod time;

pub use clock::{Instant, sleep};
pub use files::{MAX_FILE_BYTES, read_bounded, read_own};
#[cfg(not(target_family = "wasm"))]
pub use files::{new_private_file, write_again};
pub use source::Source;
pub use text::{ZoneId, clean, fault_code, from_hex, hex, parse_zone_id};
pub use time::{now, stamp, utc};
