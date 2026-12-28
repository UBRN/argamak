//! The simulated multimedia unit, which comes in several kinds.

use super::{car, psa};
use argamak::read;
use std::path::{Path, PathBuf};

/// F080 of 22 bytes with a supplier in bytes 6-7 and a variant in 19-22.
pub fn f080(supplier: &str, variant: &str) -> String {
    let text =
        format!("62 F0 80 99 99 99 99 80 {supplier} 99 99 99 99 80 00 01 FF FF 00 01 {variant}");
    let data: Vec<&str> = text.split(' ').collect();
    let mut lines = vec![format!("664 10 {:02X} {}", data.len(), data[..6].join(" "))];
    for (index, chunk) in data[6..].chunks(7).enumerate() {
        lines.push(format!("664 2{} {}", index + 1, chunk.join(" ")));
    }
    lines.join("\r")
}

/// Two backups in `dir`, between which the colour of the light has changed from blue to amber.
pub fn two_backups(dir: &Path) -> [PathBuf; 2] {
    let amber = ("22A001", "664 04 62 A0 01 02 00 00 00");
    [("a", &[][..]), ("b", &[amber])].map(|(name, misbehave)| {
        let dir = dir.join(name);
        std::fs::create_dir(&dir).unwrap();
        let written = read::save_backup(&psa(), car(misbehave), "ivi", &dir);
        written.unwrap().file
    })
}
