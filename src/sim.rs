//! A simulated car behind a simulated ELM327. It reads and writes adapter text,
//! the same way a real adapter does, and shares no code with the request side.
//! Everything it returns is invented.
//!
//! Standard OBD-II: the engine unit at 7E8 with one stored code (P0171) and no
//! mass air flow sensor. Body computer at 752/652, with zones that show the
//! awkward cases: B001 answers only in the extended session, B002 says
//! "response pending" first, B003 always refuses and B004 never answers.
//!
//! Multimedia unit at 764/664, identifying itself as an RCC. Brakes (6AD),
//! airbag (744) and steering (6B5) give fault codes only. Three modules on
//! 29-bit identifiers give identification only.

use crate::transport::{Command, Source, Transport};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Small pieces, as a slow serial link delivers them.
const CHUNK: usize = 5;

/// Identification of the invented RCC: supplier 0003 in bytes 6-7 and software
/// variant 00000434 in bytes 19-22.
const RCC_F080: [u8; 22] = [
    0x99, 0x99, 0x99, 0x99, 0x80, 0x00, 0x03, 0x99, 0x99, 0x99, 0x99, 0x80, 0x00, 0x01, 0xFF, 0xFF,
    0x00, 0x01, 0x00, 0x00, 0x04, 0x34,
];
/// C1234-56 active and stored, U0100-00 stored.
const ABS_CODES: [[u8; 4]; 2] = [[0x52, 0x34, 0x56, 0x09], [0xC1, 0x00, 0x00, 0x08]];
/// C0545-49 stored.
const STEERING_CODES: [[u8; 4]; 1] = [[0x45, 0x45, 0x49, 0x08]];

#[derive(Default)]
struct Adapter {
    echo_off: bool,
    headers: bool,
    header: String,
    /// The upper bits of a 29-bit identifier.
    priority: String,
    long_ids: bool,
    filter: String,
    flow_header: String,
    flow_data: bool,
    flow_on: bool,
    extended: bool,
}

#[derive(Default)]
pub struct Simulator {
    adapter: Adapter,
    output: VecDeque<Vec<u8>>,
    reads: u32,
    scripted: HashMap<String, String>,
    once: HashMap<String, String>,
    hanging: Vec<String>,
    log: Arc<Mutex<Vec<String>>>,
    broken_write: Option<String>,
    slow: Option<(String, Duration)>,
    wait: Duration,
}

impl Simulator {
    pub fn new() -> Simulator {
        Simulator::default()
    }

    /// Misbehave: answer `command` (as written, such as "010C") with `reply`.
    pub fn answer(&mut self, command: &str, reply: &str) {
        self.scripted.insert(command.into(), reply.into());
    }

    /// Misbehave: answer `command` with `reply` the first time only.
    pub fn answer_first(&mut self, command: &str, reply: &str) {
        self.once.insert(command.into(), reply.into());
    }

    /// Misbehave: never answer `command`.
    pub fn hang(&mut self, command: &str) {
        self.hanging.push(command.into());
    }

    /// Misbehave: the write of `command` fails part way.
    pub fn break_write(&mut self, command: &str) {
        self.broken_write = Some(command.into());
    }

    /// Misbehave: take `delay` before answering `command`, the first time.
    pub fn slow(&mut self, command: &str, delay: Duration) {
        self.slow = Some((command.into(), delay));
    }

    /// Everything that was written to the adapter.
    pub fn log(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.log)
    }

    fn respond(&mut self, command: &str) -> String {
        if let Some(reply) = self.once.remove(command) {
            return reply;
        }
        if let Some(reply) = self.scripted.get(command) {
            return reply.clone();
        }
        match command.strip_prefix("AT") {
            Some(setting) => self.setting(setting),
            None => self.car(command),
        }
    }

    fn setting(&mut self, setting: &str) -> String {
        let value = |prefix: &str| setting.strip_prefix(prefix).map(str::to_owned);
        match setting {
            "Z" => {
                self.adapter = Adapter::default();
                return "\rELM327 v1.5 (argamak simulator)".into();
            }
            "E0" => self.adapter.echo_off = true,
            "H1" => self.adapter.headers = true,
            "D0" | "L0" | "S1" | "CAF1" | "CFC1" | "AT0" | "STFF" => {}
            "SP6" => self.adapter.long_ids = false,
            "SP7" => self.adapter.long_ids = true,
            "RV" => return "12.4V".into(),
            "FCSD 300000" => self.adapter.flow_data = true,
            "FCSM 1" => self.adapter.flow_on = true,
            _ => {
                if let Some(id) = value("SH ") {
                    self.adapter.header = id;
                } else if let Some(bits) = value("CP ") {
                    self.adapter.priority = bits;
                } else if let Some(id) = value("CRA ") {
                    self.adapter.filter = id;
                } else if let Some(id) = value("FCSH ") {
                    self.adapter.flow_header = id;
                } else {
                    return "?".into();
                }
            }
        }
        "OK".into()
    }

    fn car(&mut self, command: &str) -> String {
        let bytes: Option<Vec<u8>> = (0..command.len())
            .step_by(2)
            .map(|i| {
                command
                    .get(i..i + 2)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .collect();
        let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
            return "?".into();
        };
        let id = self.request_id();
        // A module is reached only with the matching identifier length.
        if (id.len() == 8) != self.adapter.long_ids {
            return "NO DATA".into();
        }
        match (id.as_str(), self.adapter.filter.as_str()) {
            ("" | "7DF", _) => self.engine(&bytes),
            ("752", "652") => self.body_computer(&bytes),
            ("764", "664") => self.multimedia(&bytes),
            ("6AD", "68D") => self.safety("68D", &ABS_CODES, &bytes),
            ("744", "644") => self.safety("644", &[], &bytes),
            ("6B5", "695") => self.safety("695", &STEERING_CODES, &bytes),
            ("1DD01A01", "1F402E80") => self.long_module("1F402E80", &bytes),
            ("1DD01630", "1EC60E80") => self.long_module("1EC60E80", &bytes),
            ("1DD01632", "1EC64E80") => self.long_module("1EC64E80", &bytes),
            _ => "NO DATA".into(),
        }
    }

    /// The identifier requests are sent with; "" or "7DF" is the broadcast one.
    fn request_id(&self) -> String {
        match self.adapter.header.len() {
            6 => format!("{}{}", self.adapter.priority, self.adapter.header),
            _ => self.adapter.header.clone(),
        }
    }

    fn engine(&mut self, request: &[u8]) -> String {
        self.reads += 1;
        // A value that moves a little, so that minimum and maximum differ.
        let step = (self.reads % 7) as u8;
        let data: Vec<u8> = match request {
            [0x01, pid] => match pid {
                // 01 04 05 06 07 0B 0C 0D 0E 0F 11, then more in the next range
                0x00 => vec![0x9E, 0x3E, 0x80, 0x01],
                0x20 => vec![0x00, 0x00, 0x00, 0x01],
                0x40 => vec![0x40, 0x00, 0x00, 0x00],
                0x04 => vec![0x40 + step],
                0x05 => vec![0x7B],
                0x06 => vec![0x8A + step],
                0x07 => vec![0x93],
                0x0B => vec![0x23 + step],
                0x0C => vec![0x0C, 0x80 + step * 8],
                0x0D => vec![0x00],
                0x0E => vec![0x90 + step],
                0x0F => vec![0x44],
                0x11 => vec![0x22],
                0x42 => vec![0x37, 0x78 + step],
                _ => return "NO DATA".into(),
            },
            [0x03] => vec![0x01, 0x01, 0x71],
            [0x07] | [0x0A] => vec![0x00],
            _ => return "NO DATA".into(),
        };
        let mut reply = vec![request[0] + 0x40];
        reply.extend(request.get(1));
        reply.extend(data);
        self.frames("7E8", &reply)
    }

    /// What every module does with a request it has no data for.
    fn other(&mut self, id: &str, request: &[u8]) -> String {
        match request {
            [0x10, session @ (0x01 | 0x03)] => {
                self.adapter.extended = *session == 0x03;
                self.frames(id, &[0x50, *session, 0x00, 0x32, 0x01, 0xF4])
            }
            [0x22, ..] => self.frames(id, &[0x7F, 0x22, 0x31]),
            _ => self.frames(id, &[0x7F, request[0], 0x11]),
        }
    }

    fn identifier(&self, id: &str, did: u16, data: &[u8]) -> String {
        let mut reply = vec![0x62];
        reply.extend(did.to_be_bytes());
        reply.extend(data);
        self.frames(id, &reply)
    }

    /// Reply to 19 02: all status bits are reported.
    fn codes(&self, id: &str, records: &[[u8; 4]]) -> String {
        let mut reply = vec![0x59, 0x02, 0xFF];
        reply.extend(records.as_flattened());
        self.frames(id, &reply)
    }

    fn body_computer(&mut self, request: &[u8]) -> String {
        match request {
            [0x19, 0x02, _] => self.codes("652", &[[0x90, 0x03, 0x55, 0x08]]),
            // bytes 1-5 are a part number that names a BSI2010_EV
            [0x22, 0xF0, 0x80] => self.identifier(
                "652",
                0xF080,
                &[&[0x98, 0x09, 0x15, 0x48, 0x80][..], &[0x98; 17]].concat(),
            ),
            [0x22, high, low] => self.zone(u16::from_be_bytes([*high, *low])),
            _ => self.other("652", request),
        }
    }

    fn multimedia(&mut self, request: &[u8]) -> String {
        match request {
            [0x19, 0x02, _] => self.codes("664", &[]),
            [0x22, 0xF0, 0x80] => self.identifier("664", 0xF080, &RCC_F080),
            [0x22, 0xA0, 0x01] => self.identifier("664", 0xA001, &[0x01]),
            [0x22, 0xA0, 0x02] => self.identifier("664", 0xA002, &[0x00]),
            [0x22, 0xF1, 0x8C] => self.identifier("664", 0xF18C, b"SIMRCC000000042"),
            _ => self.other("664", request),
        }
    }

    fn safety(&mut self, id: &str, records: &[[u8; 4]], request: &[u8]) -> String {
        match request {
            [0x19, 0x02, _] => self.codes(id, records),
            _ => self.other(id, request),
        }
    }

    fn long_module(&mut self, id: &str, request: &[u8]) -> String {
        // part numbers: digits and a two letter suffix, all invented
        let part = [0x99, 0x99, 0x99, 0x99, b' ', b'A', b'A'];
        match request {
            [0x22, 0xF1, 0x20] => self.identifier(id, 0xF120, &part),
            [0x22, 0xF1, 0x2A] => self.identifier(id, 0xF12A, &part),
            [0x22, 0xF1, 0x2E] => {
                self.identifier(id, 0xF12E, &[&[1][..], part.as_slice()].concat())
            }
            [0x22, 0xF1, 0x8C] => self.identifier(id, 0xF18C, b"SIM1"),
            _ => self.other(id, request),
        }
    }

    fn zone(&mut self, did: u16) -> String {
        let data: &[u8] = match did {
            0xA001 => &[0x01],
            0xA002 => &[0x02],
            0xA003 => &[0x2D],
            0xA004 => &[0x05, 0x01, 0x2C],
            0xA005 => &[
                0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 0x01, 0x23, 0x45, 0x67,
            ],
            0xB001 if self.adapter.extended => &[0x01],
            0xB001 => return self.frames("652", &[0x7F, 0x22, 0x7F]),
            0xB002 => &[0x07],
            0xB004 => return "NO DATA".into(),
            0xF18C => b"SIMSN000000042",
            0xF190 => b"TEST0000000000001",
            _ => return self.frames("652", &[0x7F, 0x22, 0x31]),
        };
        let answer = self.identifier("652", did, data);
        if did == 0xB002 {
            format!("{}\r{answer}", self.frames("652", &[0x7F, 0x22, 0x78]))
        } else {
            answer
        }
    }

    /// Formats a message as the adapter shows its CAN frames.
    fn frames(&self, id: &str, message: &[u8]) -> String {
        let line = |start: &[u8], data: &[u8]| {
            let mut bytes = [start, data].concat();
            bytes.resize(8, 0);
            let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            if self.adapter.headers {
                // A 29-bit identifier is shown as four pairs.
                let id = match id.len() {
                    8 => [&id[..2], &id[2..4], &id[4..6], &id[6..]].join(" "),
                    _ => id.to_owned(),
                };
                format!("{id} {}", pairs.join(" "))
            } else {
                pairs.join(" ")
            }
        };
        let length = message.len();
        if length <= 7 {
            return line(&[length as u8], message);
        }
        let (first, rest) = message.split_at(6);
        let mut lines = vec![line(&[0x10 | (length >> 8) as u8, length as u8], first)];
        // To a module outside standard OBD, the adapter can only ask for the rest
        // of a long reply when flow control was set up for that module.
        let module = !matches!(self.adapter.header.as_str(), "" | "7DF");
        let flow = self.adapter.flow_on
            && self.adapter.flow_data
            && self.adapter.flow_header == self.request_id();
        if !module || flow {
            for (index, chunk) in rest.chunks(7).enumerate() {
                lines.push(line(&[0x20 | ((index + 1) % 16) as u8], chunk));
            }
        }
        lines.join("\r")
    }

    fn deliver(&mut self, text: &str) {
        let chunks = text.as_bytes().chunks(CHUNK);
        self.output.extend(chunks.map(<[u8]>::to_vec));
    }
}

impl Simulator {
    /// One command line as the adapter receives it, without its end.
    pub(crate) fn line(&mut self, command: &str) -> io::Result<()> {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(command.to_owned());
        if self.broken_write.as_deref() == Some(command) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "write failed"));
        }
        if let Some((_, delay)) = self.slow.take_if(|(slow, _)| slow == command) {
            self.wait = delay;
        }
        let echo = if self.adapter.echo_off {
            String::new()
        } else {
            format!("{command}\r")
        };
        let reply = self.respond(command);
        if !self.hanging.iter().any(|h| h == command) {
            self.deliver(&format!("{echo}{reply}\r\r>"));
        }
        Ok(())
    }
}

impl Transport for Simulator {
    fn send(&mut self, command: &Command) -> io::Result<()> {
        self.line(command.wire().trim_end_matches('\r'))
    }

    fn receive(&mut self, _timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        std::thread::sleep(std::mem::take(&mut self.wait));
        // Nothing is ever on its way later, so an empty queue is a timeout.
        Ok(self.output.pop_front())
    }

    fn source(&self) -> Source {
        Source::Simulator
    }
}
