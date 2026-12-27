//! Where an entry comes from, whether it may be used here, and how sure it is.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Evidence {
    /// A public source says it.
    Documented,
    /// A person says it worked, or went wrong, on a car.
    Reported,
    /// Seen on a car, with a test report.
    Confirmed,
}

/// What allows the entry to be here. A licence that is not listed cannot be written down, so a file
/// that names one does not load.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Origin {
    #[serde(rename = "own observation")]
    OwnObservation,
    #[serde(rename = "MIT")]
    Mit,
    #[serde(rename = "Apache-2.0")]
    Apache2,
    #[serde(rename = "BSD-2-Clause")]
    Bsd2,
    #[serde(rename = "BSD-3-Clause")]
    Bsd3,
    /// The source has another licence. One fact was taken from it, such as an address, and is said
    /// in our own words; nothing was copied.
    #[serde(rename = "fact")]
    Fact,
}

/// The car on which an entry was seen to be true.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmed {
    pub car: String,
    pub year: u16,
    pub adapter: String,
    /// "2026-01-31"
    pub date: String,
    /// The test report.
    pub report: String,
}
