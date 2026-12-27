//! Words and formats that every layer shares. Nothing here knows about cars or links.

mod files;
mod source;
mod text;
mod time;

pub use files::{MAX_FILE_BYTES, new_private_file, read_bounded, read_own, write_again};
pub use source::Source;
pub use text::{ZoneId, clean, fault_code, from_hex, hex, parse_zone_id};
pub use time::{now, stamp, utc};
