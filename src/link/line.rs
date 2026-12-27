//! What may go to an adapter. The text is private to this file and there is one way to make each type,
//! so tests/layers.rs can see every place that makes one.

/// One line for an adapter that changes nothing in the car. Only the car layer makes one, from a
/// fixed adapter command or a request that passed the guard; a test looks for any other place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line(String);

impl Line {
    pub(crate) fn new(text: String) -> Line {
        Line(text)
    }

    pub fn text(&self) -> &str {
        &self.0
    }

    /// The bytes on the wire.
    pub(super) fn wire(&self) -> Vec<u8> {
        format!("{}\r", self.0).into_bytes()
    }
}

/// One line that changes something in a car. Only the car layer makes one, from a change request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeLine(String);

impl ChangeLine {
    pub(crate) fn new(text: String) -> ChangeLine {
        ChangeLine(text)
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}
