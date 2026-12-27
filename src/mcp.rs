//! MCP server on stdio. The target is fixed by the start arguments; no tool can
//! change it or unmask identity data. Only the protocol goes to stdout.

use crate::ops::{self, Config};
use crate::transport::{Command, Source, Transport};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Clone)]
struct Server {
    config: Arc<Config>,
    /// Held while a call talks to the car.
    car: Arc<Mutex<()>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiveArguments {
    #[serde(default)]
    sensors: Vec<String>,
    samples: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneArguments {
    module: String,
    zone: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FaultArguments {
    module: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleArguments {
    module: String,
}

fn object(value: Value) -> JsonObject {
    value.as_object().cloned().unwrap_or_default()
}

fn tools(config: &Config) -> Vec<Tool> {
    let target = config.source().word();
    let none = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let live = json!({"type": "object", "additionalProperties": false, "properties": {
        "sensors": {"type": "array", "items": {"type": "string", "enum": ops::sensor_names()},
            "description": "Values to read; all of them when left out."},
        "samples": {"type": "integer", "minimum": 1, "maximum": ops::MAX_SAMPLES,
            "description": "Readings per value, 1 when left out."}
    }});
    let zones = json!({"type": "object", "additionalProperties": false, "required": ["module"],
    "properties": {
        "module": {"type": "string", "description": "Module name from list_profiles, such as bsi."},
        "zone": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "One zone id. Without it every zone is read, which is slow and long."}
    }});
    let faults = json!({"type": "object", "additionalProperties": false, "properties": {
        "module": {"type": "string",
            "description": "One module of the profile, such as abs. Without it: the standard codes \
                            of the emission related modules."}
    }});
    let identify = json!({"type": "object", "additionalProperties": false, "required": ["module"],
    "properties": {
        "module": {"type": "string", "description": "Module name from list_profiles, such as ivi."}
    }});
    let tool = |name: &'static str, what: &str, schema: &Value| {
        let text = format!("{what} Read only. Target: {target}.");
        Tool::new(name, text, object(schema.clone()))
            .with_annotations(ToolAnnotations::new().read_only(true))
    };
    vec![
        tool(
            "list_profiles",
            "Car profiles, their modules and status.",
            &none,
        ),
        tool(
            "list_ports",
            "Serial ports on this computer. Opens nothing.",
            &none,
        ),
        tool(
            "status",
            "Adapter, voltage, and whether the car answers.",
            &none,
        ),
        tool(
            "read_faults",
            "Stored, pending and permanent fault codes. A list that could not be read is null, \
             not empty. With a module name, the codes of that one module only.",
            &faults,
        ),
        tool(
            "read_live",
            "Live values with minimum, maximum and mean.",
            &live,
        ),
        tool(
            "read_zones",
            "Configuration zones of one module. Identity data is hidden.",
            &zones,
        ),
        tool(
            "identify",
            "What one module says it is. Identity data is hidden.",
            &identify,
        ),
    ]
}

/// Reads the arguments. A client's values are never repeated in the error.
fn parse<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, ErrorData> {
    let arguments = arguments.unwrap_or_default();
    let invalid = || ErrorData::invalid_params("invalid arguments; see the tool's schema", None);
    // Left out and null are different: the schema has no null.
    if arguments.values().any(Value::is_null) {
        return Err(invalid());
    }
    serde_json::from_value(Value::Object(arguments)).map_err(|_| invalid())
}

/// The tool result as JSON, and whether nothing at all could be read.
fn answer<T: serde::Serialize>(
    result: Result<T, String>,
    nothing: impl FnOnce(&T) -> bool,
) -> Result<(Value, bool), String> {
    let result = result?;
    let failed = nothing(&result);
    let value = serde_json::to_value(result).map_err(|e| e.to_string())?;
    Ok((value, failed))
}

type Cancelled = Box<dyn Fn() -> bool + Send>;
type Work = Box<dyn FnOnce(&Config, Cancelled) -> Result<(Value, bool), String> + Send>;

struct Job {
    uses_car: bool,
    work: Work,
}

fn car_job(
    work: impl FnOnce(&Config, Cancelled) -> Result<(Value, bool), String> + Send + 'static,
) -> Job {
    Job {
        uses_car: true,
        work: Box::new(work),
    }
}

fn local_job(work: fn(&Config) -> Result<(Value, bool), String>) -> Job {
    Job {
        uses_car: false,
        work: Box::new(move |config, _| work(config)),
    }
}

/// A connection that writes nothing more once the call has been cancelled.
struct Stoppable {
    car: Box<dyn Transport>,
    cancelled: Cancelled,
}

impl Stoppable {
    fn new(car: Box<dyn Transport>, cancelled: impl Fn() -> bool + Send + 'static) -> Stoppable {
        Stoppable {
            car,
            cancelled: Box::new(cancelled),
        }
    }
}

impl Transport for Stoppable {
    fn send(&mut self, command: &Command) -> io::Result<()> {
        if (self.cancelled)() {
            return Err(io::Error::other("the call was cancelled"));
        }
        self.car.send(command)
    }
    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        self.car.receive(timeout)
    }
    fn source(&self) -> Source {
        self.car.source()
    }
}

fn open(config: &Config, cancelled: Cancelled) -> Result<Box<dyn Transport>, String> {
    // Opening a port already touches the adapter.
    if cancelled() {
        return Err("the call was cancelled".into());
    }
    Ok(Box::new(Stoppable::new(config.open()?, cancelled)))
}

/// Arguments are checked in full before anything is opened.
fn job(name: &str, arguments: Option<JsonObject>) -> Result<Job, ErrorData> {
    Ok(match name {
        "list_profiles" => {
            parse::<NoArguments>(arguments)?;
            local_job(|config| answer(Ok(ops::profiles(config)), |_| false))
        }
        "list_ports" => {
            parse::<NoArguments>(arguments)?;
            // Serial ports only: no tool starts a Bluetooth scan.
            local_job(|config| answer(ops::ports(config, false), |_| false))
        }
        "status" => {
            parse::<NoArguments>(arguments)?;
            car_job(|config, cancelled| {
                let status = open(config, cancelled).and_then(|car| ops::status(config, car));
                answer(status, |_| false)
            })
        }
        "read_faults" => match parse::<FaultArguments>(arguments)?.module {
            None => car_job(|config, cancelled| {
                let faults = open(config, cancelled).and_then(|car| ops::faults(config, car));
                answer(faults, |f| !(f.stored.ok || f.pending.ok || f.permanent.ok))
            }),
            Some(module) => car_job(move |config, cancelled| {
                ops::plan_faults(config, &module)?;
                let faults = open(config, cancelled)
                    .and_then(|car| ops::module_faults(config, car, &module));
                answer(faults, |f| f.codes.is_none())
            }),
        },
        "identify" => {
            let args: ModuleArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                ops::plan_identify(config, &args.module)?;
                let found = open(config, cancelled)
                    .and_then(|car| ops::identify(config, car, &args.module, false));
                answer(found, |f| f.identifiers.iter().all(|i| !i.ok))
            })
        }
        "read_live" => {
            let args: LiveArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                let samples = args.samples.unwrap_or(1);
                ops::plan_live(&args.sensors, samples)?;
                let live = open(config, cancelled)
                    .and_then(|car| ops::live(config, car, &args.sensors, samples));
                answer(live, |l| l.readings.iter().all(|r| r.state == "error"))
            })
        }
        "read_zones" => {
            let args: ZoneArguments = parse(arguments)?;
            car_job(move |config, cancelled| {
                let plan = ops::plan_zones(config, &args.module, args.zone.as_deref())?;
                let zones = open(config, cancelled)
                    .and_then(|car| ops::read_zones(config, car, plan, false));
                answer(zones, |z| z.zones.iter().all(|zone| !zone.ok))
            })
        }
        _ => return Err(ErrorData::invalid_params("unknown tool", None)),
    })
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("argamak", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!(
                "Read-only access to a car. Nothing can be written or cleared. Target: {}. \
                 A value that is null was not read; it does not mean that all is well.",
                self.config.source().word()
            ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools(&self.config)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let cancel = context.ct.clone();
        let cancelled = move || cancel.is_cancelled();
        let result = self.perform(&request.name, request.arguments, cancelled);
        Ok(result.await?.into())
    }
}

impl Server {
    async fn perform(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
        cancelled: impl Fn() -> bool + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
        let job = job(name, arguments)?;
        // One conversation with the car at a time, and no queue behind it.
        let turn = match job.uses_car {
            false => None,
            true => match Arc::clone(&self.car).try_lock_owned() {
                Ok(turn) => Some(turn),
                Err(_) => {
                    return Ok(self.failure("busy: another call is using the car; try again"));
                }
            },
        };
        let config = Arc::clone(&self.config);
        // Serial input and output block, so they run off the async runtime.
        let done = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            (job.work)(&config, Box::new(cancelled))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(match done {
            Ok((value, false)) => CallToolResult::structured(value),
            Ok((value, true)) => CallToolResult::structured_error(value),
            Err(error) => self.failure(&error),
        })
    }

    fn failure(&self, error: &str) -> CallToolResult {
        CallToolResult::structured_error(json!({"source": self.config.source(), "error": error}))
    }
}

/// Serves until the client closes stdin.
pub fn serve(config: Config) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let server = Server {
            config: Arc::new(config),
            car: Arc::default(),
        };
        let running = server
            .serve(rmcp::transport::io::stdio())
            .await
            .map_err(|e| format!("MCP start failed: {e}"))?;
        running.waiting().await.map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile;

    fn server_config() -> Config {
        Config {
            port: None,
            ble: None,
            profile: profile::load("generic-obd").unwrap(),
            zones_dir: None,
            definitions: None,
        }
    }

    fn server() -> Server {
        Server {
            config: Arc::new(server_config()),
            car: Arc::default(),
        }
    }

    fn run(
        server: &Server,
        name: &str,
        cancelled: impl Fn() -> bool + Send + 'static,
    ) -> Option<CallToolResult> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let call = server.perform(name, None, cancelled);
        let limited = async { tokio::time::timeout(Duration::from_secs(2), call).await };
        let done = runtime.block_on(limited).ok().map(Result::unwrap);
        // A call stuck waiting for its turn must not hang the test.
        runtime.shutdown_background();
        done
    }

    fn text(result: &CallToolResult) -> String {
        result.structured_content.as_ref().unwrap().to_string()
    }

    #[test]
    fn a_second_call_for_the_car_is_told_it_is_busy() {
        let server = server();
        let turn = Arc::clone(&server.car).try_lock_owned().unwrap();
        let result = run(&server, "status", || false).expect("an answer, not a queue");
        assert_eq!(result.is_error, Some(true));
        assert!(text(&result).contains("busy"));
        // calls that do not touch the car are still answered
        let profiles = run(&server, "list_profiles", || false).unwrap();
        assert_eq!(profiles.is_error, Some(false));
        drop(turn);
        let status = run(&server, "status", || false).unwrap();
        assert_eq!(status.is_error, Some(false));
    }

    #[test]
    fn a_cancelled_call_sends_nothing_more() {
        let result = run(&server(), "read_faults", || true).unwrap();
        assert_eq!(result.is_error, Some(true), "{}", text(&result));

        let car = crate::sim::Simulator::new();
        let log = car.log();
        let seen = Arc::clone(&log);
        // cancelled once the second data request has gone out
        let cancelled = move || seen.lock().unwrap().iter().any(|c| c == "0100");
        let car = Box::new(Stoppable::new(Box::new(car), cancelled));
        assert!(ops::faults(&server().config, car).is_ok_and(|f| !f.stored.ok));
        let log = log.lock().unwrap();
        assert_eq!(log.last().map(String::as_str), Some("0100"));
    }

    #[test]
    fn a_cancelled_call_does_not_open_the_port() {
        let server = Server {
            config: Arc::new(Config {
                port: Some("/dev/argamak-no-such-port".into()),
                ..server_config()
            }),
            car: Arc::default(),
        };
        let result = run(&server, "status", || true).unwrap();
        assert!(text(&result).contains("cancelled"), "{}", text(&result));
    }
}
