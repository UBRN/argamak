//! Reading a file that anybody may have written.

use std::io::{self, Read};
use std::path::Path;

/// The largest known definition file has about 200 KB.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// More than a store grows to in years.
const MAX_STORE_BYTES: u64 = 256 * 1024 * 1024;

/// Reads a file of the store. Anything but a file of a sensible size is an error: a pipe would never
/// end, and a file that grew out of all measure would take the memory.
pub fn read_own(path: &Path) -> io::Result<Vec<u8>> {
    let about = std::fs::metadata(path)?;
    if !about.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    if about.len() > MAX_STORE_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    std::fs::read(path)
}

/// Reads a file, but never more than the limit. The error does not say where
/// the file is: the caller knows what may be shown.
pub fn read_bounded(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text))
        .map_err(|e| format!("cannot be read: {e}"))?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("is too large".into());
    }
    Ok(text)
}
