//! The tools as a client sees them: names, descriptions and argument schemas.

use crate::car::Config;
use crate::read;
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde_json::{Value, json};

fn object(value: Value) -> JsonObject {
    value.as_object().cloned().unwrap_or_default()
}

pub fn tools(config: &Config) -> Vec<Tool> {
    let target = config.target.source().word();
    let none = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let live = json!({"type": "object", "additionalProperties": false, "properties": {
        "sensors": {"type": "array", "items": {"type": "string", "enum": read::sensor_names()},
            "description": "Values to read; all of them when left out."},
        "samples": {"type": "integer", "minimum": 1, "maximum": read::MAX_SAMPLES,
            "description": "Readings per value, 1 when left out."}
    }});
    let zones = json!({"type": "object", "additionalProperties": false, "required": ["module"],
    "properties": {
        "module": {"type": "string", "description": "Module name from list_profiles, such as bsi."},
        "zone": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "One zone id. Without it every zone is read, which is slow and long."},
        "from": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "Go on from this zone id: the next_zone of the result before."}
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
            "Configuration zones of one module. Identity data is hidden. A long module comes in \
             parts: while next_zone is set, call again with it as from.",
            &zones,
        ),
        tool(
            "identify",
            "What one module says it is. Identity data is hidden.",
            &identify,
        ),
    ]
}
