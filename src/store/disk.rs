//! The few file operations the store needs, each one durable when it returns.

use super::StoreError;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) fn failed(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> StoreError {
    let path = path.to_path_buf();
    move |source| StoreError::Io {
        action,
        path,
        source,
    }
}

fn sync_dir(dir: &Path) -> Result<(), StoreError> {
    File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(failed("sync the directory", dir))
}

/// Makes the directory if needed. Returns its full path and what tells it apart from any other.
pub(crate) fn directory(path: &Path) -> Result<(PathBuf, (u64, u64)), StoreError> {
    let missing: Vec<&Path> = path
        .ancestors()
        .take_while(|level| !level.as_os_str().is_empty() && !level.exists())
        .collect();
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(failed("make the directory", path))?;
    let full = path.canonicalize().map_err(failed("resolve", path))?;
    // The names of new directories live in their parents.
    for level in full.ancestors().skip(1).take(missing.len()) {
        sync_dir(level)?;
    }
    let meta = full.metadata().map_err(failed("look at", &full))?;
    Ok((full, (meta.dev(), meta.ino())))
}

/// Locks the directory itself, so that there is no lock file that someone could delete. The system
/// releases the lock when the process ends, however it ends.
pub(crate) fn lock(dir: &Path) -> Result<File, StoreError> {
    let handle = File::open(dir).map_err(failed("open", dir))?;
    match handle.try_lock() {
        Ok(()) => Ok(handle),
        Err(TryLockError::WouldBlock) => Err(StoreError::InUse),
        Err(TryLockError::Error(source)) => Err(failed("lock", dir)(source)),
    }
}

/// Makes an empty file if there is none; an existing one is left as it is.
pub(crate) fn ensure_file(path: &Path) -> Result<(), StoreError> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(failed("create", path))?;
    path.parent().map_or(Ok(()), sync_dir)
}

/// Adds one line to a file that must already exist.
///
/// If the last write was cut off, its line is ended with `~` first. That keeps it from ever being
/// read as a whole record.
pub(crate) fn append_line(path: &Path, line: &[u8]) -> Result<(), StoreError> {
    let append = || -> io::Result<()> {
        let mut file = OpenOptions::new().read(true).append(true).open(path)?;
        let length = file.metadata()?.len();
        let mut last = *b"\n";
        if let Some(end) = length.checked_sub(1) {
            file.read_exact_at(&mut last, end)?;
        }
        let repair: &[u8] = if last == *b"\n" { b"" } else { b"~\n" };
        file.write_all(&[repair, line, b"\n"].concat())?;
        file.sync_all()
    };
    append().map_err(failed("add to", path))
}

/// Writes `dir/file` so that it is either whole or absent. A name that is taken is an error of the
/// kind `AlreadyExists`. The file system has to support hard links, which FAT and exFAT do not.
///
/// A temporary file left by a killed write stays where it is.
pub(crate) fn write_new(dir: &Path, file: &str, bytes: &[u8]) -> Result<(), StoreError> {
    let mut number = 0u32;
    let (temp, mut handle) = loop {
        let temp = dir.join(format!(".{file}.{number}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
        {
            Ok(handle) => break (temp, handle),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                number = number.saturating_add(1);
            }
            Err(error) => return Err(failed("create", &temp)(error)),
        }
    };
    let target = dir.join(file);
    let named = handle
        // The mode given at creation can be narrowed by the umask.
        .set_permissions(Permissions::from_mode(0o600))
        .and_then(|()| handle.write_all(bytes))
        .and_then(|()| handle.sync_all())
        .map_err(failed("write", &temp))
        // Unlike a rename, a link fails when the name is taken, so nothing is ever replaced.
        .and_then(|()| fs::hard_link(&temp, &target).map_err(failed("write", &target)));
    // What is left without a name is of no use, whether that worked or not.
    let removed = fs::remove_file(&temp).map_err(failed("remove", &temp));
    named.and(removed)?;
    sync_dir(dir)
}
