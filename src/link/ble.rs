//! Bluetooth LE adapters carry the ELM327 text over two GATT characteristics:
//! one is written to, one notifies the answers. Everything that decides what
//! may be connected and written is here, behind [`Radio`], so that it is tested
//! without a radio.
//!
//! The service profiles and the adapter name rule are ported from Caruspex
//! (MIT), see THIRD_PARTY.md.

#[cfg(not(target_family = "wasm"))]
use super::radio::Btle;
use super::{Line, Transport};
use crate::common::{Source, clean};
use serde::{Deserialize, Serialize};
use std::io;
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
pub struct Characteristic {
    /// The full 128-bit form, lower case.
    pub uuid: String,
    pub notify: bool,
    pub write: bool,
    pub write_without_response: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Service {
    pub uuid: String,
    pub characteristics: Vec<Characteristic>,
}

/// A device that was seen while scanning.
#[derive(Clone, Debug)]
pub struct Found {
    pub id: String,
    pub name: String,
}

/// The two characteristics of an adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Channel {
    pub service: String,
    pub notify: String,
    pub write: String,
    /// Whether the write is confirmed by the adapter.
    pub confirmed: bool,
}

/// What argamak needs from a Bluetooth stack. Every call returns in bounded
/// time.
pub trait Radio: Send {
    /// The named devices in range. Nothing is connected.
    fn scan(&mut self) -> Result<Vec<Found>, String>;
    /// Connects and lists the services. Nothing is written.
    fn connect(&mut self, id: &str) -> Result<Vec<Service>, String>;
    /// Switches the notifications of the channel on.
    fn subscribe(&mut self, channel: &Channel) -> Result<(), String>;
    fn write(&mut self, channel: &Channel, bytes: &[u8]) -> io::Result<()>;
    /// Waits up to `timeout` for more notified bytes.
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
    fn disconnect(&mut self);
}

/// A connected adapter.
pub struct Ble {
    radio: Box<dyn Radio>,
    channel: Channel,
}

/// Words that only OBD adapters carry in their names.
const ADAPTER_WORDS: [&str; 18] = [
    "obd",
    "elm327",
    "elm 327",
    "vlink",
    "v-link",
    "vgate",
    "obdlink",
    "veepeak",
    "konnwei",
    "kiwi",
    "lelink",
    "carista",
    "vlinker",
    "scan tool",
    "obdii",
    "wic_",
    "unicarscan",
    "viecar",
];

/// Whether a device name is one that only OBD adapters use. A serial channel
/// proves nothing: lamps, toys and receipt printers offer the same services,
/// and a command sent to them may switch or print something.
pub fn is_adapter_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // "iCar Pro" and "V-iCar", not "MiniCar".
    let icar = name.match_indices("icar").any(|(at, _)| {
        let before = name.get(..at).and_then(|start| start.chars().next_back());
        !before.is_some_and(char::is_alphanumeric)
    });
    icar || ADAPTER_WORDS.iter().any(|word| name.contains(word))
}

/// The service, notify and write characteristic of known adapters. A 16-bit
/// identifier stands for the Bluetooth base form.
const PROFILES: [(&str, &str, &str); 6] = [
    ("fff0", "fff1", "fff2"),
    // Vgate iCar Pro, "IOS-Vlink"
    ("18f0", "2af0", "2af1"),
    ("ffe0", "ffe1", "ffe1"),
    ("fee0", "fee1", "fee3"),
    (
        "e7810a71-73ae-499d-8c15-faa9aef0c3f2",
        "bef8d6c9-9c21-4c9e-b632-bd58c1009f9f",
        "bef8d6c9-9c21-4c9e-b632-bd58c1009f9f",
    ),
    // Nordic UART
    (
        "6e400001-b5a3-f393-e0a9-e50e24dcca9e",
        "6e400003-b5a3-f393-e0a9-e50e24dcca9e",
        "6e400002-b5a3-f393-e0a9-e50e24dcca9e",
    ),
];

fn full(uuid: &str) -> String {
    match uuid.len() {
        4 => format!("0000{uuid}-0000-1000-8000-00805f9b34fb"),
        _ => uuid.to_owned(),
    }
}

/// The channel of the first known profile the device offers in full.
fn known_channel(services: &[Service]) -> Option<Channel> {
    PROFILES.iter().find_map(|&(service, notify, write)| {
        let offered = services.iter().find(|s| s.uuid == full(service))?;
        let find = |uuid: &str, able: fn(&Characteristic) -> bool| {
            let uuid = full(uuid);
            offered
                .characteristics
                .iter()
                .find(|c| c.uuid == uuid && able(c))
        };
        find(notify, |c| c.notify)?;
        let written = find(write, |c| c.write || c.write_without_response)?;
        Some(Channel {
            service: full(service),
            notify: full(notify),
            write: full(write),
            confirmed: written.write,
        })
    })
}

/// The services of a device with their characteristics, for a person to pass on. The numbers are those of
/// a kind of device, not of one device.
fn offered(services: &[Service]) -> String {
    let short = |uuid: &str| {
        let base = uuid.strip_prefix("0000");
        let base = base.and_then(|rest| rest.strip_suffix("-0000-1000-8000-00805f9b34fb"));
        clean(base.unwrap_or(uuid))
    };
    let one = |service: &Service| {
        let parts = service.characteristics.iter().map(|c| {
            let can = [
                (c.notify, " notify"),
                (c.write, " write"),
                (c.write_without_response, " send"),
            ];
            let can = can
                .into_iter()
                .filter_map(|(able, word)| able.then_some(word));
            format!("{}{}", short(&c.uuid), can.collect::<String>())
        });
        format!(
            "{} ({})",
            short(&service.uuid),
            parts.collect::<Vec<_>>().join(", ")
        )
    };
    match services.is_empty() {
        true => "nothing".into(),
        false => services.iter().map(one).collect::<Vec<_>>().join("; "),
    }
}

/// The bytes every Bluetooth LE device takes in one write.
const PIECE: usize = 20;

impl Ble {
    /// Connects to the adapter called `name`. Refuses before anything is
    /// written: a name that is not an adapter's is not even looked for, and a
    /// device without a known adapter service is let go again.
    pub fn connect(name: &str, radio: Box<dyn Radio>) -> Result<Ble, String> {
        Ble::connect_again(name, radio, &mut None)
    }

    /// The same for one of several connections of a command. `first` is the adapter that it began with, and
    /// gets it the first time.
    pub fn connect_again(
        name: &str,
        mut radio: Box<dyn Radio>,
        first: &mut Option<String>,
    ) -> Result<Ble, String> {
        check_name(name)?;
        let named = |device: &Found| device.name == name;
        let other = |device: &Found| first.as_ref().is_some_and(|id| *id != device.id);
        let mut found = radio.scan()?;
        if !found.iter().any(|device| named(device) && !other(device)) {
            // An adapter that was let go a moment ago can take a while to show itself again.
            found = radio.scan()?;
        }
        let mut matching = found.iter().filter(|device| named(device));
        let device = matching.next().ok_or_else(|| {
            format!(
                "no Bluetooth device called {name} was found. Is the adapter powered, and is no \
                 other app connected to it?"
            )
        })?;
        if matching.next().is_some() {
            return Err(format!(
                "more than one device is called {name}; nothing is connected"
            ));
        }
        if other(device) {
            return Err(format!(
                "the {name} that is here now is another one than at the beginning of this command, and may \
                 be in another car; nothing is connected to it. Look whether your adapter still sits in \
                 its socket, go away from other cars, and run the command again"
            ));
        }
        first.get_or_insert_with(|| device.id.clone());
        let services = radio.connect(&device.id)?;
        let channel = channel(name, &services).inspect_err(|_| radio.disconnect())?;
        // From here on, dropping the value disconnects.
        let mut ble = Ble { radio, channel };
        ble.radio.subscribe(&ble.channel).map_err(|e| {
            format!(
                "cannot listen to {name}: {e}. Some adapters have to be paired first: accept the \
                 system's request or pair it in the Bluetooth settings, then try again"
            )
        })?;
        Ok(ble)
    }

    fn write_in_pieces(&mut self, bytes: &[u8]) -> io::Result<()> {
        for piece in bytes.chunks(PIECE) {
            self.radio.write(&self.channel, piece)?;
        }
        Ok(())
    }
}

/// The services of all known adapters. A browser shows a page no others.
pub fn known_services() -> Vec<String> {
    PROFILES.iter().map(|(service, ..)| full(service)).collect()
}

/// The way to talk to a connected device, when it is an adapter. Nothing was written to it before.
pub fn channel(name: &str, services: &[Service]) -> Result<Channel, String> {
    check_name(name)?;
    known_channel(services).ok_or_else(|| {
        format!(
            "{name} does not offer a known OBD adapter service; nothing was written to it. It \
             offers: {}. Send this line with the name of the adapter, so that it can be added",
            offered(services)
        )
    })
}

/// Refuses a device whose name is not one of an adapter.
pub fn check_name(name: &str) -> Result<(), String> {
    match is_adapter_name(name) {
        true => Ok(()),
        false => Err(format!(
            "{} does not look like the name of an OBD adapter; nothing is connected",
            clean(name)
        )),
    }
}

impl Drop for Ble {
    fn drop(&mut self) {
        self.radio.disconnect();
    }
}

impl Transport for Ble {
    fn send(&mut self, line: &Line) -> io::Result<()> {
        self.write_in_pieces(&line.wire())
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.radio.receive(timeout)
    }

    fn source(&self) -> Source {
        Source::Vehicle
    }
}

/// Connects to the adapter with this name, as [`Ble::connect_again`] says.
#[cfg(not(target_family = "wasm"))]
pub fn open(name: &str, first: &mut Option<String>) -> Result<Ble, String> {
    // Checked first: starting Bluetooth can ask the person for permission.
    check_name(name)?;
    Ble::connect_again(name, Box::new(Btle::new()?), first)
}

/// What is in range.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, PartialEq, Eq)]
pub struct InRange {
    /// The names that look like OBD adapters.
    pub adapters: Vec<String>,
    /// How many other devices there are. Their names are other people's and are not told, but a number
    /// above zero shows that Bluetooth works and that the adapter is what is missing.
    pub others: usize,
}

/// Looks for adapters. Nothing is connected.
#[cfg(not(target_family = "wasm"))]
pub fn scan() -> Result<InRange, String> {
    Ok(sorted_out(Btle::new()?.scan()?))
}

#[cfg(not(target_family = "wasm"))]
fn sorted_out(found: Vec<Found>) -> InRange {
    let names = found.into_iter().map(|device| device.name);
    let (mut adapters, others): (Vec<String>, Vec<String>) =
        names.partition(|name| is_adapter_name(name));
    adapters.sort();
    InRange {
        adapters: adapters.iter().map(|name| clean(name)).collect(),
        others: others.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::sim::Simulator;
    use std::sync::{Arc, Mutex};

    fn uuid(short: &str) -> String {
        format!("0000{short}-0000-1000-8000-00805f9b34fb")
    }

    fn service(service: &str, characteristics: &[(&str, bool, bool)]) -> Service {
        Service {
            uuid: uuid(service),
            characteristics: characteristics
                .iter()
                .map(|&(short, notify, write)| Characteristic {
                    uuid: uuid(short),
                    notify,
                    write,
                    write_without_response: false,
                })
                .collect(),
        }
    }

    fn vgate() -> Vec<Service> {
        vec![service(
            "18f0",
            &[("2af0", true, false), ("2af1", false, true)],
        )]
    }

    #[derive(Default)]
    struct Air {
        found: Vec<&'static str>,
        /// The identifier of the first device in `found`; the others follow it.
        first_id: usize,
        services: Vec<Service>,
        calls: Vec<String>,
        writes: Vec<(String, Vec<u8>)>,
        line: Vec<u8>,
        car: Simulator,
        refuses_subscribe: bool,
        /// How many scans it does not show up in.
        hidden_scans: usize,
    }

    /// A radio that reaches the simulated adapter.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Air>>);

    impl Fake {
        fn new(found: &[&'static str], services: Vec<Service>) -> Fake {
            let fake = Fake::default();
            fake.air().found = found.to_vec();
            fake.air().services = services;
            fake
        }
        fn air(&self) -> std::sync::MutexGuard<'_, Air> {
            self.0.lock().unwrap()
        }
        fn connect(&self, name: &str) -> Result<Ble, String> {
            Ble::connect(name, Box::new(self.clone()))
        }
        fn connect_again(&self, name: &str, first: &mut Option<String>) -> Result<Ble, String> {
            Ble::connect_again(name, Box::new(self.clone()), first)
        }
    }

    impl Radio for Fake {
        fn scan(&mut self) -> Result<Vec<Found>, String> {
            self.air().calls.push("scan".into());
            if self.air().hidden_scans > 0 {
                self.air().hidden_scans -= 1;
                return Ok(Vec::new());
            }
            let air = self.air();
            Ok(air
                .found
                .iter()
                .zip(air.first_id..)
                .map(|(name, id)| (id, name))
                .map(|(id, name)| Found {
                    id: id.to_string(),
                    name: (*name).to_owned(),
                })
                .collect())
        }
        fn connect(&mut self, id: &str) -> Result<Vec<Service>, String> {
            self.air().calls.push(format!("connect {id}"));
            Ok(self.air().services.clone())
        }
        fn subscribe(&mut self, channel: &Channel) -> Result<(), String> {
            let call = format!("subscribe {}", &channel.notify[4..8]);
            self.air().calls.push(call);
            match self.air().refuses_subscribe {
                true => Err("Bluetooth did not answer in time".into()),
                false => Ok(()),
            }
        }
        fn write(&mut self, channel: &Channel, bytes: &[u8]) -> io::Result<()> {
            let mut air = self.air();
            air.writes
                .push((channel.write[4..8].to_owned(), bytes.to_vec()));
            air.line.extend(bytes);
            if air.line.ends_with(b"\r") {
                let line = String::from_utf8(std::mem::take(&mut air.line)).unwrap();
                air.car.line(line.trim_end())?;
            }
            Ok(())
        }
        fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
            self.air().car.receive(timeout)
        }
        fn disconnect(&mut self) {
            self.air().calls.push("disconnect".into());
        }
    }

    #[test]
    fn only_names_of_obd_adapters_count() {
        for name in [
            "IOS-Vlink",
            "Android-Vlink",
            "OBDII",
            "OBDLink CX",
            "vLinker MC-IOS",
            "iCar Pro BLE",
            "V-iCar",
            "Veepeak",
            "WiC_a1b2c3",
        ] {
            assert!(is_adapter_name(name), "{name}");
        }
        for name in [
            "",
            "MiniCar 42",
            "BLE Device",
            "Govee_H6008",
            "MPT-II",
            "Headphones",
        ] {
            assert!(!is_adapter_name(name), "{name}");
        }
    }

    #[test]
    fn other_devices_are_counted_and_not_named() {
        let mut radio = Fake::new(&["Kitchen lamp", "IOS-Vlink", "Anna's phone"], vgate());
        let found = sorted_out(radio.scan().unwrap());
        assert_eq!(found.adapters, ["IOS-Vlink"]);
        assert_eq!(found.others, 2);
    }

    #[test]
    fn another_device_is_not_even_looked_for() {
        let fake = Fake::new(&["Govee_H6008"], vgate());
        assert!(
            fake.connect("Govee_H6008")
                .is_err_and(|e| e.contains("does not look like"))
        );
        assert!(fake.air().calls.is_empty());
    }

    #[test]
    fn the_named_adapter_must_be_there_exactly_once() {
        let fake = Fake::new(&["OBDII", "Kitchen lamp"], vgate());
        let error = fake.connect("IOS-Vlink").err().unwrap();
        assert!(
            error.contains("IOS-Vlink") && !error.contains("Kitchen"),
            "{error}"
        );
        let fake = Fake::new(&["IOS-Vlink", "IOS-Vlink"], vgate());
        assert!(
            fake.connect("IOS-Vlink")
                .is_err_and(|e| e.contains("more than one"))
        );
        assert_eq!(fake.air().calls, ["scan"]);
    }

    #[test]
    fn nothing_is_written_without_a_known_adapter_service() {
        for services in [
            vec![],
            // the right service without the right characteristics
            vec![service(
                "18f0",
                &[("2af0", true, false), ("2aff", false, true)],
            )],
            // the right characteristics that cannot do what is needed
            vec![service(
                "18f0",
                &[("2af0", false, false), ("2af1", false, true)],
            )],
            // a vendor service that could carry text
            vec![service(
                "abcd",
                &[("abc1", true, false), ("abc2", false, true)],
            )],
        ] {
            let fake = Fake::new(&["IOS-Vlink"], services);
            let error = fake.connect("IOS-Vlink").err().unwrap();
            assert!(error.contains("nothing was written"), "{error}");
            // what it does offer, so that one try at the car is enough to add it
            let offered = fake.air().services.first().map(|s| s.uuid[4..8].to_owned());
            assert!(offered.is_none_or(|uuid| error.contains(&uuid)), "{error}");
            assert_eq!(fake.air().calls, ["scan", "connect 0", "disconnect"]);
            assert!(fake.air().writes.is_empty());
        }
    }

    /// An adapter may take a while to show itself again after a connection was closed.
    #[test]
    fn an_adapter_that_is_not_seen_at_once_is_looked_for_once_more() {
        let fake = Fake::new(&["IOS-Vlink"], vgate());
        fake.air().hidden_scans = 1;
        assert!(fake.connect("IOS-Vlink").is_ok());
        assert_eq!(fake.air().calls[..3], ["scan", "scan", "connect 0"]);

        let fake = Fake::new(&["IOS-Vlink"], vgate());
        fake.air().hidden_scans = 5;
        assert!(fake.connect("IOS-Vlink").is_err());
        assert_eq!(fake.air().calls, ["scan", "scan"]);
    }

    /// Between two connections of one command the adapter goes and that of another car comes.
    #[test]
    fn a_command_goes_on_with_the_adapter_it_began_with() {
        let fake = Fake::new(&["IOS-Vlink"], vgate());
        let mut first = None;
        drop(fake.connect_again("IOS-Vlink", &mut first).unwrap());
        // the same one again, which may take a while to show itself
        fake.air().hidden_scans = 1;
        drop(fake.connect_again("IOS-Vlink", &mut first).unwrap());

        fake.air().first_id = 1;
        fake.air().calls.clear();
        let error = fake.connect_again("IOS-Vlink", &mut first).err().unwrap();
        assert!(
            error.contains("the IOS-Vlink that is here now is another one")
                && !error.contains("  "),
            "{error}"
        );
        assert_eq!(fake.air().calls, ["scan", "scan"]);
        // Another command begins with whatever is there.
        assert!(fake.connect("IOS-Vlink").is_ok());
    }

    #[test]
    fn a_refused_subscription_says_to_pair() {
        let fake = Fake::new(&["OBDLink CX"], vgate());
        fake.air().refuses_subscribe = true;
        let error = fake.connect("OBDLink CX").err().unwrap();
        assert!(
            error.contains("pair") && error.contains("in time"),
            "{error}"
        );
        assert!(fake.air().writes.is_empty());
    }

    #[test]
    fn commands_go_to_the_write_characteristic_in_short_pieces() {
        let fake = Fake::new(&["Kitchen lamp", "IOS-Vlink"], vgate());
        let mut ble = fake.connect("IOS-Vlink").unwrap();
        assert_eq!(fake.air().calls, ["scan", "connect 1", "subscribe 2af0"]);
        ble.send(&Line::new("ATFCSD 300000".into())).unwrap();
        let long = vec![0x55u8; 45];
        ble.write_in_pieces(&long).unwrap();
        let air = fake.air();
        assert!(
            air.writes
                .iter()
                .all(|(to, bytes)| to == "2af1" && bytes.len() <= 20)
        );
        let written: Vec<u8> = air.writes.iter().flat_map(|w| w.1.clone()).collect();
        assert_eq!(written, [b"ATFCSD 300000\r".to_vec(), long].concat());
        drop(air);
        drop(ble);
        assert_eq!(
            fake.air().calls.last().map(String::as_str),
            Some("disconnect")
        );
    }

    #[test]
    fn answers_come_back_through_it_and_are_a_vehicles() {
        let fake = Fake::new(&["IOS-Vlink"], vgate());
        let mut ble = fake.connect("IOS-Vlink").unwrap();
        ble.send(&Line::new("ATZ".into())).unwrap();
        let mut heard = Vec::new();
        while let Some(bytes) = ble.receive(Duration::ZERO).unwrap() {
            heard.extend(bytes);
        }
        let heard = String::from_utf8(heard).unwrap();
        assert!(
            heard.contains("ELM327 v1.5") && heard.ends_with('>'),
            "{heard}"
        );
        assert_eq!(ble.source(), Source::Vehicle);
    }
}
