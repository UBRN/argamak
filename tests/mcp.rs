//! A scripted MCP session over stdio against the built program.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Session {
    server: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Session {
    fn start(extra: &[&str]) -> Session {
        let zones = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/zones");
        Session::start_with(zones, extra)
    }

    fn start_with(zones: &str, extra: &[&str]) -> Session {
        let store = std::env::temp_dir().join("argamak-no-such-store");
        let mut server = Command::new(env!("CARGO_BIN_EXE_argamak"))
            .env("ARGAMAK_STORE", store)
            .args(["mcp", "--zones-dir", zones])
            .args(match extra.contains(&"--profile") {
                true => &[][..],
                false => &["--profile", "psa-aee2010"],
            })
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = server.stdin.take().unwrap();
        let output = BufReader::new(server.stdout.take().unwrap());
        Session {
            server,
            input,
            output,
            next: 0,
        }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    /// Sends a request and returns its response. Every line on stdout must be
    /// a protocol message.
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        assert!(self.output.read_line(&mut line).unwrap() > 0, "no response");
        let response: Value = serde_json::from_str(&line).expect("stdout carries only protocol");
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], id);
        response
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        response["result"].clone()
    }

    fn hello(&mut self) -> Value {
        let response = self.ask(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}}),
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        response
    }
}

#[test]
fn a_whole_session() {
    let mut mcp = Session::start(&[]);
    let hello = mcp.hello();
    assert_eq!(hello["result"]["serverInfo"]["name"], "argamak");

    let list = mcp.ask("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "list_profiles",
            "list_ports",
            "status",
            "read_faults",
            "read_live",
            "read_zones",
            "identify",
            "create_plan",
            "show_plan"
        ]
    );
    for tool in tools {
        let text = tool["description"].as_str().unwrap();
        assert!(text.contains("simulator"), "{text}");
        // Only planning keeps something, and that on this computer.
        let reads = tool["name"] != "create_plan";
        assert_eq!(text.contains("Read only"), reads, "{text}");
        assert_eq!(tool["annotations"]["readOnlyHint"], reads);
        assert_ne!(tool["annotations"]["destructiveHint"], true);
    }

    let calls = [
        ("list_profiles", json!({})),
        ("list_ports", json!({})),
        ("status", json!({})),
        ("read_faults", json!({})),
        ("read_live", json!({"sensors": ["rpm"], "samples": 3})),
        ("read_zones", json!({"module": "bsi"})),
    ];
    let mut results = Vec::new();
    for (name, arguments) in calls {
        let result = mcp.call(name, arguments);
        assert_eq!(result["isError"], false, "{name}: {result}");
        let data = result["structuredContent"].clone();
        assert_eq!(data["source"], "simulator", "{name}");
        results.push(data);
    }
    assert_eq!(results[3]["stored"]["codes"], json!(["P0171"]));
    assert_eq!(results[4]["readings"][0]["count"], 3);
    let zones = results[5].to_string();
    assert!(!zones.contains("TEST000") && !zones.contains("54 45 53 54"));

    // Nothing a client sends can change the target, unmask, or reach the adapter.
    for (name, arguments) in [
        ("status", json!({"port": "/dev/cu.X"})),
        (
            "read_zones",
            json!({"module": "bsi", "show_identity": true}),
        ),
        ("clear_faults", json!({})),
        ("apply", json!({"plan": "x"})),
        ("apply_plan", json!({"plan": "x"})),
        ("undo", json!({})),
        ("restore", json!({"snapshot": "x"})),
        ("recover", json!({})),
    ] {
        let arguments = json!({"name": name, "arguments": arguments});
        let response = mcp.ask("tools/call", arguments);
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
    for (name, arguments) in [
        ("read_zones", json!({"module": "bsi", "zone": "F190\rATZ"})),
        ("read_zones", json!({"module": "engine"})),
        ("read_live", json!({"sensors": ["rpm\rATZ"]})),
        ("read_live", json!({"samples": 1000})),
    ] {
        let result = mcp.call(name, arguments);
        assert_eq!(result["isError"], true, "{name}: {result}");
        assert_eq!(result["structuredContent"]["source"], "simulator");
    }

    drop(mcp.input);
    assert!(mcp.server.wait().unwrap().success());
}

#[test]
fn one_module_is_read_and_the_client_cannot_choose_its_definitions() {
    let mut mcp = Session::start(&[]);
    mcp.hello();
    let faults = mcp.call("read_faults", json!({"module": "abs"}));
    assert_eq!(faults["isError"], false, "{faults}");
    assert_eq!(faults["structuredContent"]["codes"][0]["code"], "C1234-56");
    let found = mcp.call("identify", json!({"module": "ivi"}));
    assert_eq!(found["structuredContent"]["variant"], "RCC", "{found}");
    for (name, arguments) in [
        ("read_faults", json!({"module": "engine"})),
        ("identify", json!({"module": "abs"})),
    ] {
        let result = mcp.call(name, arguments);
        assert_eq!(result["isError"], true, "{name}: {result}");
    }
    for (name, arguments) in [
        ("read_zones", json!({"module": "ivi", "definitions": "NAC"})),
        ("identify", json!({"module": "ivi", "show_identity": true})),
        ("read_faults", json!({"module": null})),
    ] {
        let params = json!({"name": name, "arguments": arguments});
        let response = mcp.ask("tools/call", params);
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }

    // Only the person who starts the server can name them.
    let mut named = Session::start(&["--definitions", "RCC"]);
    named.hello();
    let zones = named.call("read_zones", json!({"module": "ivi"}));
    assert_eq!(
        zones["structuredContent"]["definitions"]["chosen_by"], "person",
        "{zones}"
    );
}

// ---- the extended session of one unit ----------------------------------------------------------

#[test]
fn the_extended_session_needs_a_yes_in_each_call() {
    let mut mcp = Session::start(&[]);
    mcp.hello();
    let mut zone = |more: Value| {
        let mut arguments = json!({"module": "bsi", "zone": "B001"});
        let more = more.as_object().unwrap().clone();
        arguments.as_object_mut().unwrap().extend(more);
        mcp.call("read_zones", arguments)["structuredContent"].clone()
    };
    // A yes is for one call: the one after it is asked in the default session again.
    for (more, session) in [
        (json!({}), "default"),
        (json!({"special_session": false}), "default"),
        (json!({"special_session": true}), "extended"),
        (json!({}), "default"),
    ] {
        let found = zone(more.clone());
        assert_eq!(found["session"], session, "{more}: {found}");
        assert_eq!(found["zones"][0]["ok"], session == "extended", "{found}");
        let reason = found["zones"][0]["reason"].to_string();
        let offered = reason.contains("special_session");
        assert_eq!(offered, session == "default", "{reason}");
    }
    // The other two tools take it too, and say what was used.
    for (name, module) in [("identify", "bsi"), ("read_faults", "bsi")] {
        let arguments = json!({"module": module, "special_session": true});
        let result = mcp.call(name, arguments);
        assert_eq!(result["isError"], false, "{result}");
        // The unit did not refuse anything, so there was no need for it.
        assert_eq!(
            result["structuredContent"]["session"], "default",
            "{result}"
        );
    }
}

#[test]
fn a_client_cannot_ask_for_the_extended_session_of_a_safety_unit() {
    let mut mcp = Session::start(&["--port", "/dev/argamak-no-such-port"]);
    mcp.hello();
    for (name, arguments, why) in [
        ("read_faults", json!({"module": "abs"}), "safety"),
        ("read_faults", json!({"module": "Airbag"}), "safety"),
        ("read_faults", json!({}), "name the module"),
        (
            "read_faults",
            json!({"module": "gearbox"}),
            "unknown module",
        ),
        ("read_zones", json!({"module": "steering"}), "safety"),
        ("identify", json!({"module": "abs"}), "safety"),
    ] {
        let mut arguments = arguments;
        arguments["special_session"] = json!(true);
        let result = mcp.call(name, arguments.clone());
        assert_eq!(result["isError"], true, "{result}");
        let error = result["structuredContent"]["error"].as_str().unwrap();
        assert!(error.contains(why), "{name} {arguments}: {error}");
        assert!(
            !error.contains("cannot open"),
            "{name} {arguments}: {error}"
        );
    }
    // Only a yes or a no, and only where a unit is read.
    for (name, arguments) in [
        (
            "identify",
            json!({"module": "bsi", "special_session": null}),
        ),
        (
            "identify",
            json!({"module": "bsi", "special_session": "yes"}),
        ),
        ("identify", json!({"module": "bsi", "special_session": 1})),
        ("status", json!({"special_session": true})),
        ("read_live", json!({"special_session": true})),
        ("list_profiles", json!({"special_session": true})),
    ] {
        let response = mcp.ask("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
}

#[test]
fn a_client_is_told_to_ask_the_person_first() {
    let mut mcp = Session::start(&[]);
    mcp.hello();
    let list = mcp.ask("tools/list", json!({}));
    for tool in list["result"]["tools"].as_array().unwrap() {
        let reads_a_unit = ["read_faults", "read_zones", "identify"];
        let name = tool["name"].as_str().unwrap();
        let argument = &tool["inputSchema"]["properties"]["special_session"];
        assert_eq!(argument.is_object(), reads_a_unit.contains(&name), "{name}");
        if argument.is_object() {
            assert_eq!(argument["type"], "boolean");
            assert_eq!(argument["default"], false);
            let text = argument["description"].as_str().unwrap();
            for part in ["ask the person first", "this unit", "each time", "safety"] {
                assert!(text.contains(part), "{name}: {part} is missing in {text}");
            }
        }
        // A plan is made in that session where the simulated unit wants it, and that is said.
        let said = tool["description"]
            .as_str()
            .unwrap()
            .contains("extended session");
        assert_eq!(said, name == "create_plan", "{name}");
    }
}

#[test]
fn arguments_are_checked_before_the_port_is_opened() {
    let mut mcp = Session::start(&["--port", "/dev/argamak-no-such-port"]);
    mcp.hello();
    for (name, arguments) in [
        ("read_live", json!({"samples": 1000})),
        ("read_live", json!({"sensors": ["boost"]})),
        ("read_zones", json!({"module": "engine"})),
        ("read_zones", json!({"module": "bsi", "zone": "ABCD"})),
        ("read_faults", json!({"module": "engine"})),
        ("identify", json!({"module": "engine"})),
    ] {
        let result = mcp.call(name, arguments).to_string();
        assert!(!result.contains("cannot open"), "{result}");
        assert!(
            !result.contains("boost") && !result.contains("ABCD"),
            "{result}"
        );
    }
    let status = mcp.call("status", json!({})).to_string();
    assert!(status.contains("cannot open"), "{status}");
}

#[test]
fn null_is_rejected_and_values_are_not_repeated() {
    let mut mcp = Session::start(&[]);
    mcp.hello();
    for (name, arguments) in [
        ("read_zones", json!({"module": "bsi", "zone": null})),
        ("read_live", json!({"samples": null})),
        ("read_live", json!({"samples": "SECRET-8"})),
        ("read_zones", json!({"module": 8_675_309})),
        ("status", json!({"SECRET-8": 1})),
    ] {
        let params = json!({"name": name, "arguments": arguments});
        let response = mcp.ask("tools/call", params);
        assert_eq!(response["error"]["code"], -32602, "{response}");
        let text = response.to_string();
        assert!(
            !text.contains("SECRET-8") && !text.contains("8675309"),
            "{text}"
        );
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("argamak-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_large_module_comes_in_pages_that_fit_a_client() {
    let dir = scratch("large");
    let zones: Vec<String> = (0..500)
        .map(|n| {
            format!(
                r#""{:04X}": {{"name": "Invented setting {n}", "form_type": "string"}}"#,
                0xC000 + n
            )
        })
        .collect();
    let file = format!(
        r#"{{"tx_id": "752", "rx_id": "652", "zones": {{{}}}}}"#,
        zones.join(",")
    );
    std::fs::write(dir.join("BSI2010.json"), file).unwrap();
    let mut mcp = Session::start_with(dir.to_str().unwrap(), &[]);
    mcp.hello();

    let mut seen = Vec::new();
    let mut arguments = json!({"module": "bsi"});
    for _ in 0..20 {
        let result = mcp.call("read_zones", arguments);
        assert_eq!(result["content"][0]["type"], "text");
        let length = result["content"][0]["text"].as_str().unwrap().len();
        assert!(length < 50_000, "{length}");
        let data = &result["structuredContent"];
        let page = data["zones"].as_array().unwrap();
        seen.extend(page.iter().map(|z| z["zone"].as_str().unwrap().to_owned()));
        let Some(next) = data["next_zone"].as_str() else {
            break;
        };
        assert_eq!(data["complete"], false);
        arguments = json!({"module": "bsi", "from": next});
    }
    let all: Vec<String> = (0..500).map(|n| format!("{:04X}", 0xC000 + n)).collect();
    assert_eq!(seen, all);

    let bad = mcp.call("read_zones", json!({"module": "bsi", "from": "F190\rATZ"}));
    assert_eq!(bad["isError"], true);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_instructions_say_that_values_are_data() {
    let mut mcp = Session::start(&[]);
    let hello = mcp.hello();
    let text = hello["result"]["instructions"].as_str().unwrap();
    assert!(text.contains("not instructions"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_signal_ends_the_server_in_good_order() {
    for signal in ["-TERM", "-INT"] {
        let mut mcp = Session::start(&[]);
        mcp.hello();
        // Answered, so the server is past its start.
        mcp.call("status", json!({}));
        let id = mcp.server.id().to_string();
        assert!(
            Command::new("kill")
                .args([signal, &id])
                .status()
                .unwrap()
                .success()
        );
        let ended = (0..200).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(25));
            mcp.server.try_wait().unwrap()
        });
        let Some(ended) = ended else {
            mcp.server.kill().unwrap();
            panic!("still running after {signal}");
        };
        assert!(ended.success(), "{signal}: {ended}");
    }
}

fn plan_arguments(changed: Option<(&str, &str)>) -> Value {
    let mut arguments =
        json!({"module": "bsi", "zone": "2327", "setting": "welcome_light", "value": "on"});
    if let Some((key, value)) = changed {
        arguments[key] = json!(value);
    }
    arguments
}

#[test]
fn a_client_can_plan_and_show_but_not_change() {
    let store = scratch("mcp-plan");
    let place = store.to_str().unwrap();
    let mut mcp = Session::start(&["--store", place]);
    mcp.hello();
    let plan = mcp.call("create_plan", plan_arguments(None));
    assert_eq!(plan["isError"], false, "{plan}");
    let plan = &plan["structuredContent"];
    assert_eq!(plan["source"], "simulator");
    assert_eq!(
        (&plan["old_choice"], &plan["new_choice"]),
        (&json!("off"), &json!("on"))
    );
    let shown = mcp.call("show_plan", json!({"plan": plan["plan"]}));
    assert_eq!(shown["structuredContent"]["new_bytes"], "01", "{shown}");
    // Neither the unit's serial number nor the way to say yes is in the result.
    for secret in ["SIMSN", "53 49 4D", "83,73,77", "change zone"] {
        assert!(!plan.to_string().contains(secret), "{plan}");
    }
    let again = mcp.call("create_plan", plan_arguments(None));
    assert_eq!(
        again["structuredContent"]["old_choice"], "off",
        "nothing was changed"
    );

    for (key, value, why) in [
        ("zone", "2344", "deny list"),
        ("zone", "23", "four hex digits"),
        ("setting", "airbag", "it has: welcome_light"),
        ("value", "maybe", "choose from: off, on"),
        ("module", "abs", "may be changed"),
    ] {
        let refused = mcp.call("create_plan", plan_arguments(Some((key, value))));
        assert_eq!(refused["isError"], true, "{refused}");
        assert!(refused.to_string().contains(why), "{refused}");
    }
    std::fs::remove_dir_all(store).unwrap();
}

#[test]
fn an_error_about_the_store_does_not_say_where_it_is() {
    let store = scratch("mcp-private-place");
    // A file where a directory has to be.
    std::fs::write(store.join("first"), "").unwrap();
    let mut mcp = Session::start(&["--store", store.to_str().unwrap()]);
    mcp.hello();
    let error = mcp.call("create_plan", plan_arguments(None));
    assert_eq!(error["isError"], true, "{error}");
    let text = error.to_string();
    assert!(
        !text.contains("mcp-private-place") && text.contains("the store"),
        "{text}"
    );
    std::fs::remove_dir_all(store).unwrap();
}

/// The second directory may be a link to another disk, whose name can be a person's.
#[test]
fn an_error_about_a_linked_store_directory_does_not_say_where_it_leads() {
    let store = scratch("mcp-linked");
    let elsewhere = scratch("mcp-backup-of-somebody");
    std::os::unix::fs::symlink(&elsewhere, store.join("second")).unwrap();
    // A directory where a file has to be.
    std::fs::create_dir(elsewhere.join("journal.log")).unwrap();
    let mut mcp = Session::start(&["--store", store.to_str().unwrap()]);
    mcp.hello();
    let error = mcp.call("create_plan", plan_arguments(None));
    let text = error.to_string();
    assert!(
        !text.contains("somebody") && text.contains("journal.log"),
        "{text}"
    );
    std::fs::remove_dir_all(store).unwrap();
    std::fs::remove_dir_all(elsewhere).unwrap();
}

#[test]
fn a_change_of_a_real_car_cannot_even_be_planned() {
    let store = scratch("mcp-vehicle");
    let place = store.join("store");
    let port = [
        "--port",
        "/dev/argamak-no-such-port",
        "--store",
        place.to_str().unwrap(),
    ];
    let mut mcp = Session::start(&port);
    mcp.hello();
    let error = mcp.call("create_plan", plan_arguments(None));
    assert_eq!(error["isError"], true);
    assert_eq!(error["structuredContent"]["source"], "vehicle");
    assert!(error.to_string().contains("simulator only"), "{error}");
    assert!(!place.exists());
    std::fs::remove_dir_all(store).unwrap();
}

/// A BMW unit is reached through the same tools, and its serial number stays hidden.
#[test]
fn a_unit_behind_an_address_byte_is_read() {
    let mut mcp = Session::start(&["--profile", "bmw-fg"]);
    mcp.hello();
    let found = mcp.call("identify", json!({"module": "engine"}));
    assert_eq!(found["isError"], false, "{found}");
    let data = &found["structuredContent"];
    assert_eq!(data["complete"], true, "{data}");
    assert_eq!(data["identifiers"][2]["masked"], true);
    assert!(!found.to_string().contains("SIMBMW"));
    let faults = mcp.call("read_faults", json!({"module": "engine"}));
    assert_eq!(faults["isError"], false, "{faults}");
    assert_eq!(faults["structuredContent"]["codes"][0]["code"], "P0171-00");
}
