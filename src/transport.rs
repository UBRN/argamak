//! How commands reach an adapter. A transport accepts only [`Command`]: a fixed
//! adapter command or a request that passed the guard. No caller can hand it text.

use crate::guard::Request;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::time::Duration;

/// Where data comes from. Each transport says it for itself.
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

/// A CAN identifier: 11 bits, written as three hex digits, or 29 bits, written
/// as eight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CanId {
    extended: bool,
    value: u32,
}

impl CanId {
    /// An 11-bit identifier; higher bits are dropped.
    pub const fn standard(value: u16) -> CanId {
        CanId {
            extended: false,
            value: (value & 0x7FF) as u32,
        }
    }

    pub fn parse(text: &str) -> Option<CanId> {
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let (extended, highest) = match text.len() {
            3 => (false, 0x7FF),
            8 => (true, 0x1FFF_FFFF),
            _ => return None,
        };
        let value = u32::from_str_radix(text, 16).ok()?;
        (value <= highest).then_some(CanId { extended, value })
    }

    pub fn is_extended(self) -> bool {
        self.extended
    }

    /// One of the identifiers ISO 15765-4 gives to answers of standard OBD.
    pub fn is_obd_answer(self) -> bool {
        !self.extended && (0x7E8..=0x7EF).contains(&self.value)
    }
}

impl std::fmt::Display for CanId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.extended {
            true => write!(f, "{:08X}", self.value),
            false => write!(f, "{:03X}", self.value),
        }
    }
}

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
    FlowControlOn,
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
            AtCommand::Header(id) if id.extended => {
                format!("ATSH {:06X}", id.value & 0x00FF_FFFF)
            }
            AtCommand::Header(id) => format!("ATSH {id}"),
            AtCommand::CanPriority(id) => format!("ATCP {:02X}", id.value >> 24),
            AtCommand::ReceiveFilter(id) => format!("ATCRA {id}"),
            AtCommand::FlowControlHeader(id) => format!("ATFCSH {id}"),
            AtCommand::FlowControlData => "ATFCSD 300000".into(),
            AtCommand::FlowControlOn => "ATFCSM 1".into(),
            AtCommand::FixedTiming => "ATAT0".into(),
            AtCommand::LongTimeout => "ATSTFF".into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Command<'a> {
    Adapter(AtCommand),
    Car(&'a Request),
}

impl Command<'_> {
    /// The exact bytes written to the adapter.
    pub(crate) fn wire(&self) -> String {
        match self {
            Command::Adapter(command) => command.text() + "\r",
            Command::Car(request) => {
                let hex: String = request.bytes().iter().map(|b| format!("{b:02X}")).collect();
                hex + "\r"
            }
        }
    }
}

pub trait Transport: Send {
    fn send(&mut self, command: &Command) -> io::Result<()>;
    /// Waits up to `timeout` for more bytes. `None` means nothing arrived.
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
    fn source(&self) -> Source;
}

/// A serial port: USB, or a Bluetooth adapter paired as a serial device.
pub struct Serial {
    port: Box<dyn serialport::SerialPort>,
}

/// The speeds to open a port with, the next only when the one before is refused.
fn speeds(chosen: Option<u32>) -> Vec<u32> {
    match chosen {
        Some(speed) => vec![speed],
        // 38400 is the usual ELM327 speed; Bluetooth serial devices ignore it.
        // Some ports have no line speed and refuse to set one: 0 leaves it alone.
        None => vec![38400, 0],
    }
}

impl Serial {
    /// Opens a port at the usual ELM327 speed.
    pub fn open(path: &str) -> io::Result<Serial> {
        Serial::open_at(path, None)
    }

    /// Opens a port at the speed the person chose, or at the usual one.
    pub fn open_at(path: &str, speed: Option<u32>) -> io::Result<Serial> {
        let open = |speed| {
            serialport::new(path, speed)
                .timeout(Duration::from_secs(2))
                .open()
        };
        let speeds = speeds(speed);
        let port = open(speeds[0]).or_else(|first| {
            let later = speeds[1..].iter().find_map(|&speed| open(speed).ok());
            later.ok_or(first)
        })?;
        Ok(Serial { port })
    }
}

/// Ports macOS has of its own. No adapter is behind them.
const SYSTEM_PORTS: [&str; 3] = ["Bluetooth-Incoming-Port", "debug-console", "wlan-debug"];

/// Why a listed serial port is not one to connect to, going by its name.
pub fn port_note(path: &str) -> Option<String> {
    let macos = path
        .strip_prefix("/dev/cu.")
        .or_else(|| path.strip_prefix("/dev/tty."))?;
    if SYSTEM_PORTS.contains(&macos) {
        return Some("a system port, not an adapter".into());
    }
    path.starts_with("/dev/tty.")
        .then(|| format!("the dial-in twin of /dev/cu.{macos}; use that one"))
}

impl Transport for Serial {
    fn send(&mut self, command: &Command) -> io::Result<()> {
        self.port.set_timeout(Duration::from_secs(2))?;
        // No flush: it waits for the far end with no time limit, so a stalled
        // Bluetooth link would hang the program.
        self.port.write_all(command.wire().as_bytes())
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.port
            .set_timeout(timeout.max(Duration::from_millis(1)))?;
        let mut buffer = [0u8; 256];
        match self.port.read(&mut buffer) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the serial port closed",
            )),
            Ok(read) => Ok(Some(buffer[..read].to_vec())),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Some(Vec::new())),
            Err(e) => Err(e),
        }
    }

    fn source(&self) -> Source {
        Source::Vehicle
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serialport::{SerialPort, TTYPort};

    #[test]
    fn a_chosen_speed_is_not_replaced_by_another() {
        assert_eq!(speeds(None), [38400, 0]);
        assert_eq!(speeds(Some(115200)), [115200]);
    }

    #[test]
    fn dial_in_twins_and_system_ports_are_marked() {
        assert!(port_note("/dev/cu.usbserial-1").is_none());
        assert!(port_note("/dev/ttyUSB0").is_none());
        assert!(port_note("COM3").is_none());
        let twin = port_note("/dev/tty.usbserial-1").unwrap();
        assert!(twin.contains("/dev/cu.usbserial-1"), "{twin}");
        for path in [
            "/dev/cu.Bluetooth-Incoming-Port",
            "/dev/tty.debug-console",
            "/dev/cu.wlan-debug",
        ] {
            let note = port_note(path).unwrap();
            assert!(note.contains("system port"), "{path}: {note}");
        }
    }

    #[test]
    fn only_whole_identifiers_parse() {
        assert!(CanId::parse("752").is_some() && CanId::parse("7FF").is_some());
        assert_eq!(CanId::parse("1DD01A01").unwrap().to_string(), "1DD01A01");
        for bad in [
            "800", "75", "0752", "+52", "7 2", "752\r", "20000000", "+DD01A01",
        ] {
            assert_eq!(CanId::parse(bad), None, "{bad:?}");
        }
    }

    /// Pseudo-terminals refuse a line speed, as a Bluetooth serial port may.
    #[test]
    fn a_port_without_a_line_speed_opens() {
        let (_car_side, ours) = TTYPort::pair().unwrap();
        let path = ours.name().unwrap();
        Serial::open(&path).unwrap();
        assert!(Serial::open("/dev/argamak-no-such-port").is_err());
    }

    /// The serial code on a pseudo-terminal pair; no real port is opened.
    #[test]
    fn serial_bytes_go_both_ways() {
        let (mut car_side, ours) = TTYPort::pair().unwrap();
        car_side.set_timeout(Duration::from_secs(1)).unwrap();
        let mut serial = Serial {
            port: Box::new(ours),
        };
        let request = Request::read_identifier(0xF190);
        serial.send(&Command::Car(&request)).unwrap();
        let mut written = [0u8; 7];
        car_side.read_exact(&mut written).unwrap();
        assert_eq!(&written, b"22F190\r");

        assert_eq!(serial.source(), Source::Vehicle);
        let wait = Duration::from_millis(50);
        assert_eq!(serial.receive(wait).unwrap(), None);
        car_side.write_all(b"OK\r>").unwrap();
        let got = serial.receive(Duration::from_secs(1)).unwrap();
        assert_eq!(got.as_deref(), Some(&b"OK\r>"[..]));
    }
}
