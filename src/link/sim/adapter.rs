//! The simulated ELM327: the settings it was given, and how it prints what the car sends.

/// The settings a reset clears.
#[derive(Default)]
pub(super) struct Adapter {
    pub echo_off: bool,
    pub filter: String,
    headers: bool,
    header: String,
    /// The upper bits of a 29-bit identifier.
    priority: String,
    pub long_ids: bool,
    flow_header: String,
    flow_data: String,
    flow_on: bool,
    /// The address byte the adapter puts in front of every frame, when it was told one.
    pub address: Option<u8>,
}

impl Adapter {
    /// Takes one AT command, without its "AT". Gives what the adapter answers.
    pub fn set(&mut self, setting: &str) -> &'static str {
        let value = |prefix: &str| setting.strip_prefix(prefix).map(str::to_owned);
        match setting {
            "Z" => {
                *self = Adapter::default();
                return "\rELM327 v1.5 (argamak simulator)";
            }
            "E0" => self.echo_off = true,
            "H1" => self.headers = true,
            "D0" | "L0" | "S1" | "CAF1" | "CFC1" | "AT0" | "STFF" => {}
            "SP6" => self.long_ids = false,
            "SP7" => self.long_ids = true,
            "RV" => return "12.4V",
            "FCSM 1" => self.flow_on = true,
            "CEA" => self.address = None,
            _ => {
                if let Some(data) = value("FCSD ").filter(|data| data.ends_with("300000")) {
                    self.flow_data = data;
                } else if let Some(address) =
                    value("CEA ").and_then(|hex| u8::from_str_radix(&hex, 16).ok())
                {
                    self.address = Some(address);
                } else if let Some(id) = value("SH ") {
                    self.header = id;
                } else if let Some(bits) = value("CP ") {
                    self.priority = bits;
                } else if let Some(id) = value("CRA ") {
                    self.filter = id;
                } else if let Some(id) = value("FCSH ") {
                    self.flow_header = id;
                } else {
                    return "?";
                }
            }
        }
        "OK"
    }

    /// The identifier requests are sent with; "" or "7DF" is the broadcast one.
    pub fn request_id(&self) -> String {
        match self.header.len() {
            6 => format!("{}{}", self.priority, self.header),
            _ => self.header.clone(),
        }
    }

    /// Formats a message as the adapter shows its CAN frames.
    pub fn frames(&self, id: &str, message: &[u8]) -> String {
        self.cut(id, &[], message)
    }

    /// The same from a unit that begins every frame with the tester's byte, which leaves one byte
    /// less for the message.
    pub fn addressed_frames(&self, id: &str, message: &[u8]) -> String {
        self.cut(id, &[0xF1], message)
    }

    fn cut(&self, id: &str, front: &[u8], message: &[u8]) -> String {
        let line = |start: &[u8], data: &[u8]| {
            let mut bytes = [front, start, data].concat();
            bytes.resize(8, 0);
            let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            if self.headers {
                // A 29-bit identifier is shown as four pairs.
                let digits: Vec<char> = id.chars().collect();
                let id = match digits.len() {
                    8 => digits
                        .chunks(2)
                        .map(String::from_iter)
                        .collect::<Vec<_>>()
                        .join(" "),
                    _ => id.to_owned(),
                };
                format!("{id} {}", pairs.join(" "))
            } else {
                pairs.join(" ")
            }
        };
        let length = message.len();
        // What a first frame and a following one hold of the message; a single one holds one more
        // than the first.
        let (first_holds, next_holds) = match front {
            [] => (6, 7),
            _ => (5, 6),
        };
        let long = message
            .split_at_checked(first_holds)
            .filter(|_| length > next_holds);
        let Some((first, rest)) = long else {
            return line(&[length as u8], message);
        };
        let mut lines = vec![line(&[0x10 | (length >> 8) as u8, length as u8], first)];
        // To a module outside standard OBD, the adapter can only ask for the rest
        // of a long reply when flow control was set up for that module.
        let module = !matches!(self.header.as_str(), "" | "7DF");
        let data = match self.address {
            Some(address) => format!("{address:02X}300000"),
            None => "300000".into(),
        };
        let flow = self.flow_on && self.flow_data == data && self.flow_header == self.request_id();
        if !module || flow {
            for (number, chunk) in (0..16).cycle().skip(1).zip(rest.chunks(next_holds)) {
                lines.push(line(&[0x20 | number], chunk));
            }
        }
        lines.join("\r")
    }
}
