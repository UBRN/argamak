//! What can go wrong between the program and a control unit, and what the adapter says about it.

use crate::knowledge::CanId;

pub(super) const CONNECTION_LOST: &str = "lost the connection to the adapter";

#[derive(Debug, PartialEq, Eq, Clone, thiserror::Error)]
pub enum ElmError {
    #[error("no answer from the car (NO DATA)")]
    NoData,
    #[error("the adapter could not connect to the car (UNABLE TO CONNECT)")]
    UnableToConnect,
    #[error("CAN bus error")]
    CanError,
    #[error("the adapter was interrupted (STOPPED)")]
    Stopped,
    #[error("the adapter did not understand the command (?)")]
    UnknownCommand,
    #[error("the reply was too long for the adapter (BUFFER FULL)")]
    BufferFull,
    #[error("adapter reported {0}")]
    Adapter(&'static str),
    #[error("the adapter restarted by itself")]
    AdapterReset,
    #[error("the adapter sent data that nothing asked for")]
    Unexpected,
    #[error("the reply was cut off or had missing frames")]
    Truncated,
    #[error("unreadable reply from the adapter")]
    Garbled,
    #[error("the reply was empty")]
    Empty,
    #[error("the module refused: {}", super::reply::refusal(*.0))]
    Negative(u8),
    #[error("the extended session of this module was not allowed, so nothing was sent")]
    NotAllowed,
    #[error("the module asked for more time and no final answer arrived")]
    Pending,
    #[error("the reply does not belong to the request; another tool may be talking to the car")]
    Mismatch,
    #[error(
        "a reply did not begin with the tester's byte F1: the adapter does not address single control units \
         as an ELM327 does, or another tool is talking to the car"
    )]
    Unaddressed,
    #[error("the control unit gave two answers that do not fit together, so none is believed")]
    Contradicted,
    /// A frame alone could not prove this value.
    #[error(
        "no second reading confirmed this one, so the value changes all the time or something was lost on \
         the way"
    )]
    Unsettled,
    /// The end of one line and the beginning of the next were lost, or this unit was silent.
    #[error(
        "control unit {0} offers this too and did not answer. An answer of it that ran together with \
         the one before looks the same, so it is not known whose value this is"
    )]
    Without(CanId),
    #[error("the adapter measured a voltage that no 12 V car has, so it is not known")]
    Voltage,
    #[error("the adapter gave two different voltages, so neither of them is believed")]
    Voltages,
    #[error(
        "the adapter is still busy with something else, so it was not reset once more. Switch the ignition \
         off, unplug the adapter, wait ten seconds, plug it in and try again"
    )]
    Busy,
    #[error("the adapter did not finish its reply in time")]
    Timeout,
    /// Holds what went wrong first.
    #[error("not sent, because the connection was uncertain after this: {0}")]
    Dead(String),
    #[error("{CONNECTION_LOST}: {0}")]
    Connection(String),
    #[error("the adapter does not support the command it was given ({0})")]
    Unsupported(String),
    #[error(
        "the adapter did not identify itself as an ELM327, so it is not trusted; the car is not \
         the cause"
    )]
    NotElm327,
    #[error(
        "the adapter calls itself an ELM327 but gives no version that argamak knows, so it is not \
         trusted; the car is not the cause"
    )]
    UnknownVersion,
    #[error(
        "no readable answer to the reset; a USB adapter may use another serial speed than the \
         usual 38400, such as 115200"
    )]
    NoAdapter,
}

impl ElmError {
    /// Whether a reply came and lost something on the way. The connection is not in doubt.
    pub fn is_damage(&self) -> bool {
        matches!(
            self,
            ElmError::Truncated | ElmError::Garbled | ElmError::BufferFull
        )
    }

    /// Errors after which nothing more is sent on this connection, because the
    /// state of the adapter or of the request is not known.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            ElmError::UnableToConnect
                | ElmError::CanError
                | ElmError::Stopped
                | ElmError::UnknownCommand
                | ElmError::Adapter(_)
                | ElmError::AdapterReset
                | ElmError::Unexpected
                | ElmError::Mismatch
                | ElmError::Unaddressed
                | ElmError::Empty
                | ElmError::Pending
                | ElmError::Timeout
                | ElmError::Dead(_)
                | ElmError::Connection(_)
                | ElmError::Unsupported(_)
                | ElmError::NotElm327
                | ElmError::UnknownVersion
                | ElmError::NoAdapter
                | ElmError::Busy
        )
    }
}

/// Fixed words an adapter prints when something went wrong. The line itself is
/// never put in an error: it can carry data bytes from the car.
const FAILURES: [(&str, ElmError); 14] = [
    ("ELM327", ElmError::AdapterReset),
    ("NO DATA", ElmError::NoData),
    ("UNABLE TO CONNECT", ElmError::UnableToConnect),
    ("CAN ERROR", ElmError::CanError),
    ("STOPPED", ElmError::Stopped),
    ("BUFFER FULL", ElmError::BufferFull),
    ("BUS BUSY", ElmError::Adapter("BUS BUSY")),
    ("BUS ERROR", ElmError::Adapter("BUS ERROR")),
    ("DATA ERROR", ElmError::Adapter("DATA ERROR")),
    ("RX ERROR", ElmError::Adapter("RX ERROR")),
    ("FB ERROR", ElmError::Adapter("FB ERROR")),
    ("LV RESET", ElmError::Adapter("LV RESET")),
    ("ACT ALERT", ElmError::Adapter("ACT ALERT")),
    ("LP ALERT", ElmError::Adapter("LP ALERT")),
];

pub(super) fn failure_line(line: &str) -> Option<ElmError> {
    match line {
        "?" => Some(ElmError::UnknownCommand),
        _ if line.starts_with("ERR") => Some(ElmError::Adapter("ERR")),
        _ => {
            let mut words = FAILURES.into_iter();
            words.find_map(|(word, error)| line.contains(word).then_some(error))
        }
    }
}

/// The same text with such words on lines of their own. A lost line end would hide the frame before them.
pub(super) fn words_apart(text: &str) -> String {
    let apart = |text: String, (word, _): (&str, ElmError)| match text.contains(word) {
        true => text.replace(word, &format!("\r{word}\r")),
        false => text,
    };
    FAILURES.into_iter().fold(text.to_owned(), apart)
}
