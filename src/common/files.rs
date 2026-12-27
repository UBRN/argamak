//! Reading a file that anybody may have written.

use std::io::Read;
use std::path::Path;

/// The largest known definition file has about 200 KB.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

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
