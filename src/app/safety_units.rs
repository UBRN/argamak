//! What a person hears before a unit for safety is read: brakes, airbag, steering, driver assistance. Even
//! reading has upset such a unit in rare cases, so its list of fault codes has narrower rules than others.

use super::terminal::aside;
use crate::car::Config;
use crate::knowledge::Module;

const RULE: &str = "twice at most, and never in a special session";

/// Those of the profile whose codes can be read.
fn units(config: &Config) -> impl Iterator<Item = &Module> {
    let units = config.profile.modules.iter();
    units.filter(|unit| unit.safety && unit.codes)
}

/// Says it for each such unit among `modules`, on the error stream. Called before the adapter is opened.
pub fn announce(config: &Config, modules: &[String]) {
    let named = |unit: &&Module| {
        let mut names = modules.iter();
        names.any(|name| name.eq_ignore_ascii_case(&unit.name))
    };
    for unit in units(config).filter(named) {
        aside(&format!(
            "{} is a unit for safety: this command reads its list of fault codes {RULE}\n",
            unit.name
        ));
    }
}

/// The same for a client that reads fault codes, as part of the description of the tool. Empty when the
/// profile has no such unit.
pub fn for_clients(config: &Config) -> String {
    let units: Vec<&str> = units(config).map(|unit| unit.name.as_str()).collect();
    match units.is_empty() {
        true => String::new(),
        false => format!(
            " Units for safety ({}): one call reads the list {RULE}. Tell the person that before you \
             read one of them.",
            units.join(", ")
        ),
    }
}
