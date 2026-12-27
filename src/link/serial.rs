//! Serial ports: USB adapters, and Bluetooth adapters paired as a serial device.

use super::{Line, Transport};
use crate::common::{Source, clean};
use std::io::{self, Read, Write};
use std::time::Duration;

/// A serial port: USB, or a Bluetooth adapter paired as a serial device.
pub struct Serial {
    port: Box<dyn serialport::SerialPort>,
}

/// The speed to open a port with, and another one for when that is refused.
fn speeds(chosen: Option<u32>) -> (u32, Option<u32>) {
    match chosen {
        Some(speed) => (speed, None),
        // 38400 is the usual ELM327 speed; Bluetooth serial devices ignore it.
        // Some ports have no line speed and refuse to set one: 0 leaves it alone.
        None => (38400, Some(0)),
    }
}

impl Serial {
    /// Opens a port at the speed the person chose, or at the usual one.
    pub fn open(path: &str, speed: Option<u32>) -> io::Result<Serial> {
        let open = |speed| {
            serialport::new(path, speed)
                .timeout(Duration::from_secs(2))
                .open()
        };
        let (usual, other) = speeds(speed);
        let port = open(usual).or_else(|first| match other.map(open) {
            Some(Ok(port)) => Ok(port),
            // The first reason is the one that counts: the second try only leaves the speed alone.
            Some(Err(_)) | None => Err(first),
        })?;
        Ok(Serial { port })
    }
}

/// A serial port of this computer.
pub struct Port {
    pub path: String,
    pub kind: String,
    /// Why this is not a port to connect to, when its name shows that.
    pub note: Option<String>,
}

/// Lists the ports. Nothing is opened.
pub fn list() -> Result<Vec<Port>, String> {
    use serialport::SerialPortType;
    let found =
        serialport::available_ports().map_err(|e| format!("cannot list serial ports: {e}"))?;
    let kind = |port: SerialPortType| match port {
        SerialPortType::UsbPort(usb) => {
            clean(format!("usb {}", usb.product.unwrap_or_default()).trim_end())
        }
        SerialPortType::BluetoothPort => "bluetooth".into(),
        SerialPortType::PciPort => "pci".into(),
        SerialPortType::Unknown => "unknown".into(),
    };
    let ports = found.into_iter().map(|port| Port {
        note: port_note(&port.port_name),
        path: clean(&port.port_name),
        kind: kind(port.port_type),
    });
    Ok(ports.collect())
}

/// Ports macOS has of its own. No adapter is behind them.
const SYSTEM_PORTS: [&str; 3] = ["Bluetooth-Incoming-Port", "debug-console", "wlan-debug"];

/// Why a listed serial port is not one to connect to, going by its name.
fn port_note(path: &str) -> Option<String> {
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
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.port.set_timeout(Duration::from_secs(2))?;
        // No flush: it waits for the far end with no time limit, so a stalled
        // Bluetooth link would hang the program.
        self.port.write_all(&line.wire())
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
            Ok(read) => Ok(Some(buffer.iter().take(read).copied().collect())),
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
        assert_eq!(speeds(None), (38400, Some(0)));
        assert_eq!(speeds(Some(115200)), (115200, None));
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

    /// Pseudo-terminals refuse a line speed, as a Bluetooth serial port may.
    #[test]
    fn a_port_without_a_line_speed_opens() {
        let (_car_side, ours) = TTYPort::pair().unwrap();
        let path = ours.name().unwrap();
        Serial::open(&path, None).unwrap();
        assert!(Serial::open("/dev/argamak-no-such-port", None).is_err());
    }

    /// The serial code on a pseudo-terminal pair; no real port is opened.
    #[test]
    fn serial_bytes_go_both_ways() {
        let (mut car_side, ours) = TTYPort::pair().unwrap();
        car_side.set_timeout(Duration::from_secs(1)).unwrap();
        let mut serial = Serial {
            port: Box::new(ours),
        };
        serial.send(&Line::new("22F190".into())).unwrap();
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
