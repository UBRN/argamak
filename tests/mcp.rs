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
        let mut server = Command::new(env!("CARGO_BIN_EXE_argamak"))
            .args(["mcp", "--profile", "psa-aee2010", "--zones-dir", zones])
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
            "identify"
        ]
    );
    for tool in tools {
        let text = tool["description"].as_str().unwrap();
        assert!(
            text.contains("Read only") && text.contains("simulator"),
            "{text}"
        );
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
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
