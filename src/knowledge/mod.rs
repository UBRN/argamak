//! What is known about cars. It is data, not code: every `knowledge/<brand>/<family>.toml` is built
//! into the program by `build.rs`, and `knowledge/never-changed.toml` lists what must stay as it is.
//! Every entry says where it comes from. How to add one is in docs/KNOWLEDGE.md.

mod address;
#[cfg(test)]
mod check;
pub mod definitions;
mod evidence;
mod never;
mod profile;
mod setting;
mod written;

pub use address::CanId;
pub use evidence::{Confirmed, Evidence, Origin};
pub use never::{Never, never_changed};
pub use profile::{Module, Profile, SERIAL_NUMBER, VARIANT_IDENTIFIER, Variant, VariantMark};
pub use setting::{Choice, Field, Setting};

// `FILES`: the path of every family file below `knowledge/`, and its text.
include!(concat!(env!("OUT_DIR"), "/families.rs"));

/// Every family. The files are checked by the tests before they are built in, so an error here means
/// that this copy of the program was built without them.
pub fn all() -> Result<Vec<Profile>, String> {
    let parse = |(path, text): &(&str, &str)| {
        toml::from_str(text)
            .map_err(|e| format!("the built-in file knowledge/{path} is not valid: {e}"))
    };
    FILES.iter().map(parse).collect()
}

pub fn load(id: &str) -> Result<Profile, String> {
    let profiles = all()?;
    let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
    let unknown = format!("unknown profile; choose one of: {}", ids.join(", "));
    profiles.into_iter().find(|p| p.id == id).ok_or(unknown)
}
