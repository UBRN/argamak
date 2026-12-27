//! The tools as a client sees them: names, descriptions and argument schemas.

use crate::app::safety_units;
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
    let special = json!({"type": "boolean", "default": false,
        "description": "Allows the extended diagnostic session of this unit for this one call; some units \
                        give a part of their data only there. Set it only when a reason in a result asks \
                        for it, and ask the person first, for this unit, each time. An error for a safety \
                        unit. The result says which session was used."});
    let zones = json!({"type": "object", "additionalProperties": false, "required": ["module"],
    "properties": {
        "module": {"type": "string", "description": "Module name from `chosen` in list_profiles, such as bsi."},
        "zone": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "One zone id. Without it every zone is read, which is slow and long."},
        "from": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "Go on from this zone id: the next_zone of the result before."},
        "special_session": special
    }});
    let faults = json!({"type": "object", "additionalProperties": false, "properties": {
        "module": {"type": "string",
            "description": "One module of the profile, such as abs. Without it: the standard codes \
                            of the emission related modules."},
        "special_session": special
    }});
    let identify = json!({"type": "object", "additionalProperties": false, "required": ["module"],
    "properties": {
        "module": {"type": "string", "description": "Module name from `chosen` in list_profiles, such as ivi."},
        "special_session": special
    }});
    let tool = |name: &'static str, what: &str, schema: &Value| {
        let text = format!("{what} Read only. Target: {target}.");
        Tool::new(name, text, object(schema.clone()))
            .with_annotations(ToolAnnotations::new().read_only(true))
    };
    let plan = json!({"type": "object", "additionalProperties": false,
    "required": ["module", "zone", "setting", "value"], "properties": {
        "module": {"type": "string", "description": "Module name from `chosen` in list_profiles, such as bsi."},
        "zone": {"type": "string", "pattern": "^[0-9A-Fa-f]{4}$",
            "description": "Zone id of the setting, from the settings in list_profiles."},
        "setting": {"type": "string", "description": "Name of the setting, such as welcome_light."},
        "value": {"type": "string", "description": "Name of one of its choices, such as on."}
    }});
    let shown = json!({"type": "object", "additionalProperties": false, "required": ["plan"],
    "properties": {
        "plan": {"type": "string", "description": "Name of the plan, from create_plan."}
    }});
    // Not marked as reading only: it keeps a snapshot and the plan on this computer.
    let planning = Tool::new(
        "create_plan",
        format!(
            "Plans one change of one setting of the simulated car and returns the plan. The car is \
             read, not changed, and its unit may be asked in its extended session for that. There is no tool that applies a plan: a person does that in a \
             terminal with `argamak apply` and types a phrase. Target: {target}."
        ),
        object(plan),
    )
    .with_annotations(ToolAnnotations::new().read_only(false).destructive(false));
    vec![
        tool(
            "list_profiles",
            "Car profiles and their status. `chosen` is the one this server was started with, with its \
             modules and settings.",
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
            &format!(
                "Stored, pending and permanent fault codes. A list that could not be read is null, \
                 not empty. With a module name, the codes of that one module only.{}",
                safety_units::for_clients(config)
            ),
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
        planning,
        tool("show_plan", "A plan that was created before.", &shown),
    ]
}
