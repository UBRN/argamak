//! Finds and reads definition files in the copy of PyPSADiag that the person named. An error says
//! which file is meant, but never where the copy is: it may go to a client that should not know.

use super::{ZoneFile, parse_zone_file};
use crate::common::{clean, read_bounded};
use crate::knowledge::{CanId, Module};
use std::path::{Component, Path, PathBuf};

/// What a search for one file came to.
#[derive(Default)]
struct Search {
    found: Vec<PathBuf>,
    /// The first place that could not be looked at, and why.
    unread: Option<std::io::Error>,
}

impl Search {
    /// Looks in `dir` and in `deeper` levels below it.
    fn look(&mut self, dir: &Path, name: &str, deeper: &[()]) {
        let entries = std::fs::read_dir(dir).and_then(Iterator::collect::<Result<Vec<_>, _>>);
        let entries = entries.unwrap_or_else(|e| {
            self.unread.get_or_insert(e);
            Vec::new()
        });
        for entry in entries {
            match (entry.file_type(), deeper) {
                (Ok(kind), [_, rest @ ..]) if kind.is_dir() => self.look(&entry.path(), name, rest),
                (Ok(kind), _) if kind.is_file() && entry.file_name() == name => {
                    self.found.push(entry.path());
                }
                (Ok(_), _) => {}
                (Err(e), _) => {
                    self.unread.get_or_insert(e);
                }
            }
        }
    }
}

/// Reads one definition file of a module from the checkout the user gave.
pub fn zone_file(dir: Option<&Path>, module: &Module, name: &str) -> Result<ZoneFile, String> {
    let dir = dir.ok_or(
        "no zone definitions: give --zones-dir or ARGAMAK_ZONES_DIR (a PyPSADiag checkout)",
    )?;
    let mut search = Search::default();
    // PyPSADiag keeps the files in json/<family>/.
    search.look(dir, name, &[(); 3]);
    let path = match (&search.found[..], &search.unread) {
        ([path], _) => path,
        ([], None) => return Err(format!("{name} not found in the zones directory")),
        ([], Some(error)) => {
            return Err(format!(
                "{name} not found in the zones directory, and a part of it could not be read: {error}"
            ));
        }
        _ => {
            return Err(format!(
                "{name} exists more than once in the zones directory"
            ));
        }
    };
    let file = load_definitions(dir, path)?;
    if CanId::parse(&file.tx) != Some(module.tx) || CanId::parse(&file.rx) != Some(module.rx) {
        return Err(format!(
            "{name} is for addresses {}/{}, not {}/{}",
            file.tx, file.rx, module.tx, module.rx
        ));
    }
    Ok(file)
}

/// Parses a definition file and what it includes from the checkout at `root`.
pub fn load_definitions(root: &Path, path: &Path) -> Result<ZoneFile, String> {
    let name = path.file_name().map(Path::new).unwrap_or(path);
    let shown_path = clean(
        &path
            .strip_prefix(root)
            .unwrap_or(name)
            .display()
            .to_string(),
    );
    let at = |e: String| format!("{shown_path}: {e}");
    let text = read_bounded(path).map_err(at)?;
    let mut file = parse_zone_file(&text).map_err(at)?;
    if let Some(include) = file.include.take() {
        let shown = clean(&include);
        let inside = Path::new(&include)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !inside {
            return Err(at(format!("it includes a file outside: {shown}")));
        }
        let included = root.join(&include);
        if !included.is_file() {
            return Err(at(format!(
                "it includes {shown}, which is not in the zones directory; give the root of the \
                 checkout"
            )));
        }
        let text = read_bounded(&included).map_err(|e| at(format!("{shown} {e}")))?;
        file.add_included(&text).map_err(at)?;
    }
    Ok(file)
}
