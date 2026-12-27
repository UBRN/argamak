//! Where data comes from. Every result says it, so that invented data is never taken for a car's.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Simulator,
    Vehicle,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Source::Simulator => "simulator",
            Source::Vehicle => "vehicle",
        }
    }
}
