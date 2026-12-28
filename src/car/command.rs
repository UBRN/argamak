//! Everything an adapter can be given that changes nothing: its own commands, from a fixed list,
//! and requests that passed the guard. This is the only place that makes a [`Line`].

use super::guard::Request;
use crate::knowledge::CanId;
use crate::link::Line;

/// Every adapter command argamak can send.
#[derive(Clone, Copy, Debug)]
pub enum AtCommand {
    Reset,
    EchoOff,
    LinefeedsOff,
    SpacesOn,
    HeadersOn,
    /// No length digit between the identifier and the data.
    LengthDigitOff,
    AutoFormatOn,
    AutoFlowControlOn,
    /// ISO 15765-4 CAN, 11-bit identifiers, 500 kbit/s.
    ProtocolCan500,
    /// The same with 29-bit identifiers, for modules a profile lists.
    ProtocolCan500Extended,
    Voltage,
    /// The request identifier. Of a 29-bit one, the lower 24 bits.
    Header(CanId),
    /// The upper 5 bits of a 29-bit request identifier.
    CanPriority(CanId),
    ReceiveFilter(CanId),
    FlowControlHeader(CanId),
    FlowControlData,
    /// The same with the address of the unit in front, which the adapter does not add by itself.
    FlowControlDataTo(u8),
    FlowControlOn,
    /// The adapter puts this address in front of every frame it sends, and lets through only frames
    /// that begin with the tester's own, F1 ("CAN extended addressing", ELM327 1.4 and newer).
    ExtendedAddress(u8),
    ExtendedAddressOff,
    /// The adapter must not shorten its wait after fast answers.
    FixedTiming,
    /// Longest wait the adapter offers for a module's answer (about 1 s).
    LongTimeout,
}

impl AtCommand {
    fn text(self) -> String {
        match self {
            AtCommand::Reset => "ATZ".into(),
            AtCommand::EchoOff => "ATE0".into(),
            AtCommand::LinefeedsOff => "ATL0".into(),
            AtCommand::SpacesOn => "ATS1".into(),
            AtCommand::HeadersOn => "ATH1".into(),
            AtCommand::LengthDigitOff => "ATD0".into(),
            AtCommand::AutoFormatOn => "ATCAF1".into(),
            AtCommand::AutoFlowControlOn => "ATCFC1".into(),
            AtCommand::ProtocolCan500 => "ATSP6".into(),
            AtCommand::ProtocolCan500Extended => "ATSP7".into(),
            AtCommand::Voltage => "ATRV".into(),
            AtCommand::Header(id) if id.is_extended() => format!("ATSH {:06X}", id.split().0),
            AtCommand::Header(id) => format!("ATSH {id}"),
            AtCommand::CanPriority(id) => format!("ATCP {:02X}", id.split().1),
            AtCommand::ReceiveFilter(id) => format!("ATCRA {id}"),
            AtCommand::FlowControlHeader(id) => format!("ATFCSH {id}"),
            AtCommand::FlowControlData => "ATFCSD 300000".into(),
            AtCommand::FlowControlDataTo(address) => format!("ATFCSD {address:02X}300000"),
            AtCommand::FlowControlOn => "ATFCSM 1".into(),
            AtCommand::FixedTiming => "ATAT0".into(),
            AtCommand::LongTimeout => "ATSTFF".into(),
            AtCommand::ExtendedAddress(address) => format!("ATCEA {address:02X}"),
            AtCommand::ExtendedAddressOff => "ATCEA".into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Command<'a> {
    Adapter(AtCommand),
    Car(&'a Request),
}

impl Command<'_> {
    /// The line written to the adapter.
    pub fn line(&self) -> Line {
        Line::new(match self {
            Command::Adapter(command) => command.text(),
            Command::Car(request) => digits(&request.bytes()),
        })
    }
}

/// A request as an adapter takes it: hex digits without spaces.
pub(super) fn digits(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
