//! What can go wrong between the program and a control unit, and what the adapter says about it.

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
    #[error("the module asked for more time and no final answer arrived")]
    Pending,
    #[error("the reply does not belong to the request; another tool may be talking to the car")]
    Mismatch,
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
                | ElmError::Empty
                | ElmError::Pending
                | ElmError::Timeout
                | ElmError::Dead(_)
                | ElmError::Connection(_)
                | ElmError::Unsupported(_)
                | ElmError::NotElm327
                | ElmError::UnknownVersion
                | ElmError::NoAdapter
        )
    }
}

/// Fixed words an adapter prints when something went wrong. The line itself is
/// never put in an error: it can carry data bytes from the car.
const ADAPTER_FAILURES: [&str; 8] = [
    "BUS BUSY",
    "BUS ERROR",
    "DATA ERROR",
    "RX ERROR",
    "FB ERROR",
    "LV RESET",
    "ACT ALERT",
    "LP ALERT",
];

pub(super) fn failure_line(line: &str) -> Option<ElmError> {
    if line == "?" {
        Some(ElmError::UnknownCommand)
    } else if line.contains("ELM327") {
        Some(ElmError::AdapterReset)
    } else if line.contains("NO DATA") {
        Some(ElmError::NoData)
    } else if line.contains("UNABLE TO CONNECT") {
        Some(ElmError::UnableToConnect)
    } else if line.contains("CAN ERROR") {
        Some(ElmError::CanError)
    } else if line.contains("STOPPED") {
        Some(ElmError::Stopped)
    } else if line.contains("BUFFER FULL") {
        Some(ElmError::BufferFull)
    } else if line.starts_with("ERR") {
        Some(ElmError::Adapter("ERR"))
    } else {
        ADAPTER_FAILURES
            .iter()
            .find(|word| line.contains(*word))
            .map(|word| ElmError::Adapter(word))
    }
}
