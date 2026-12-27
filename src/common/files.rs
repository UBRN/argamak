//! Reading a file that anybody may have written, and making one that only its owner can read.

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

#[cfg(not(target_family = "wasm"))]
pub use private::{new_private_file, write_again};

#[cfg(not(target_family = "wasm"))]
mod private {
    use std::fs::{File, OpenOptions};
    use std::io::{self, Seek, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    /// Makes a file that only its owner can read. One that is there already is left alone. `what` says what
    /// it is for.
    pub fn new_private_file(path: &Path, what: &str) -> Result<File, String> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path);
        file.map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => format!(
                "{} is there already, and nothing is overwritten; name another file for the {what}",
                path.display()
            ),
            _ => format!("cannot make the {what} {}: {e}", path.display()),
        })
    }

    /// Puts this text into an open file in the place of what is there.
    pub fn write_again(file: &mut File, text: &str) -> io::Result<()> {
        file.rewind()?;
        file.write_all(text.as_bytes())?;
        file.set_len(text.len() as u64)?;
        file.sync_data()
    }
}
