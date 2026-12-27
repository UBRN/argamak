//! What a web page can ask. A question and its answer are JSON, and an answer is the same structure as
//! `--json` gives on the command line. There is no question that shows identity data, and none that
//! changes anything.

use crate::car::Config;
use crate::common::{Source, clean};
use crate::knowledge;
use crate::link::ble::{self, Service};
use crate::link::{Target, Transport};
use crate::read;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case", deny_unknown_fields)]
enum Ask {
    /// The Bluetooth services of known adapters, for the browser to look for.
    Services,
    /// Whether a device may be connected to at all, by its name.
    Check {
        name: String,
    },
    /// Which part of a connected device carries the talk with the adapter, if it is one.
    Channel {
        name: String,
        services: Vec<Service>,
    },
    Status {
        adapter: Option<String>,
    },
    Faults {
        adapter: Option<String>,
    },
    Live {
        adapter: Option<String>,
        #[serde(default)]
        sensors: Vec<String>,
        samples: u32,
    },
}

/// The adapter that was named, or the simulator.
fn config(adapter: Option<String>) -> Result<Config, String> {
    Ok(Config {
        target: match adapter {
            Some(name) => Target::Ble { name },
            None => Target::Simulator { memory: None },
        },
        profile: knowledge::load("generic-obd")?,
        zones_dir: None,
        definitions: None,
        special_session: BTreeSet::new(),
    })
}

fn json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn read<T: Serialize>(
    adapter: Option<String>,
    one: impl FnOnce(&Config, Box<dyn Transport>) -> Result<T, String>,
) -> (Source, Result<String, String>) {
    let config = match config(adapter) {
        Ok(config) => config,
        Err(reason) => return (Source::Simulator, Err(reason)),
    };
    let link = config.target.open();
    let read = link.and_then(|link| one(&config, link));
    (config.target.source(), read.and_then(|found| json(&found)))
}

/// The error as every client gets it.
#[derive(Serialize)]
struct Failure {
    source: Source,
    error: String,
}

/// Answers one question.
pub fn answer(question: &[u8]) -> String {
    let (source, answer) = match serde_json::from_slice(question) {
        Err(e) => (
            Source::Simulator,
            Err(format!("this is not a question: {e}")),
        ),
        Ok(Ask::Services) => (Source::Simulator, json(&ble::known_services())),
        Ok(Ask::Check { name }) => (
            Source::Vehicle,
            ble::check_name(&name).and_then(|()| json(&name)),
        ),
        Ok(Ask::Channel { name, services }) => {
            let channel = ble::channel(&name, &services);
            (Source::Vehicle, channel.and_then(|channel| json(&channel)))
        }
        Ok(Ask::Status { adapter }) => read(adapter, read::status),
        Ok(Ask::Faults { adapter }) => read(adapter, read::faults),
        Ok(Ask::Live {
            adapter,
            sensors,
            samples,
        }) => read(adapter, |config, link| {
            read::live(config, link, &sensors, samples)
        }),
    };
    let failed = |error: String| {
        let error = clean(&error);
        // Words and a source can always be written.
        json(&Failure { source, error }).unwrap_or_default()
    };
    answer.unwrap_or_else(failed)
}

/// The way in from the page, and the way out.
#[cfg(target_family = "wasm")]
mod door {
    #[link(wasm_import_module = "argamak")]
    unsafe extern "C" {
        /// Puts the question into this place, which holds exactly its length.
        safe fn question(into: *mut u8);
        /// Takes the answer.
        safe fn answer(text: *const u8, length: usize);
    }

    /// Answers the question of `length` bytes that waits outside.
    #[unsafe(no_mangle)]
    extern "C" fn ask(length: usize) {
        let mut text = vec![0; length];
        question(text.as_mut_ptr());
        let found = super::answer(&text);
        answer(found.as_ptr(), found.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn asked(question: Value) -> Value {
        serde_json::from_str(&answer(question.to_string().as_bytes())).unwrap()
    }

    #[test]
    fn the_simulator_answers_when_no_adapter_is_named() {
        assert_eq!(asked(json!({ "ask": "status" }))["source"], "simulator");
        let faults = asked(json!({ "ask": "faults" }));
        assert_eq!(faults["stored"]["codes"], json!(["P0171"]));
        let live = asked(json!({ "ask": "live", "sensors": ["rpm"], "samples": 2 }));
        assert_eq!(live["readings"][0]["count"], 2);
    }

    #[test]
    fn a_device_that_is_no_adapter_is_not_connected() {
        let service = json!({ "uuid": "000018f0-0000-1000-8000-00805f9b34fb", "characteristics": [
            { "uuid": "00002af0-0000-1000-8000-00805f9b34fb", "notify": true, "write": false,
              "write_without_response": false },
            { "uuid": "00002af1-0000-1000-8000-00805f9b34fb", "notify": false, "write": true,
              "write_without_response": false },
        ]});
        let ask = |name: &str, services: Value| {
            asked(json!({ "ask": "channel", "name": name, "services": services }))
        };
        let found = ask("IOS-Vlink", json!([service]));
        assert!(
            found["write"].as_str().unwrap().starts_with("00002af1"),
            "{found}"
        );
        assert_eq!(found["confirmed"], true);
        assert!(ask("Kitchen lamp", json!([service]))["error"].is_string());
        let check = |name: &str| asked(json!({ "ask": "check", "name": name }));
        assert_eq!(check("IOS-Vlink"), "IOS-Vlink");
        assert!(check("Kitchen lamp")["error"].is_string());
        assert!(ask("IOS-Vlink", json!([]))["error"].is_string());
        let services = asked(json!({ "ask": "services" }));
        assert!(services.as_array().unwrap().contains(&service["uuid"]));
    }

    #[test]
    fn only_these_questions_are_understood() {
        for question in [
            json!({ "ask": "write" }),
            json!({ "ask": "status", "show_identity": true }),
            json!({ "ask": "identify", "module": "bsi" }),
            json!([]),
        ] {
            assert!(asked(question.clone())["error"].is_string(), "{question}");
        }
        assert!(answer(&[0xFF]).contains("not a question"));
        // A name that is not an adapter's is refused before anything is opened.
        let lamp = asked(json!({ "ask": "status", "adapter": "Kitchen lamp" }));
        assert!(
            lamp["error"]
                .as_str()
                .unwrap()
                .contains("does not look like")
        );
    }
}
