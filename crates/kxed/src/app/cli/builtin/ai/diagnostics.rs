use super::super::short_type_name;
use crate::app::App;
use serde_json::{json, Value};

pub(super) fn collect(
    app: &App,
    procedures: &[Value],
    events: &[Value],
    residents: &[Value],
) -> Vec<Value> {
    let mut items = Vec::new();
    let readers = app.command_readers();
    let has_plugin = |needle: &str| {
        readers
            .iter()
            .any(|id| short_type_name(id.name()).contains(needle))
    };
    let has_auth = app.serves_plugin_procedures() || has_plugin("Auth");
    if !has_auth {
        let guarded: Vec<&str> = procedures
            .iter()
            .filter(|proc| proc.get("exposure").and_then(Value::as_str) == Some("authenticated"))
            .filter_map(|proc| proc.get("name").and_then(Value::as_str))
            .filter(|name| !name.starts_with("auth.") && !name.starts_with("task."))
            .collect();
        if !guarded.is_empty() {
            items.push(json!({
                "kind": "auth_plugin_missing",
                "procedures": guarded,
                "remediation": "External procedures require authentication by default. Register AuthPlugin on App, or mark public procedures with #[query(public)] / #[mutation(public)].",
            }));
        }
    }
    if !has_plugin("Security") {
        let mut rate_limited: Vec<&str> = kxed_runtime::procedure::procedures()
            .map(|reg| reg.descriptor)
            .filter(|desc| desc.layers.iter().any(|layer| layer.name == "rate_limit"))
            .map(|desc| desc.name)
            .collect();
        rate_limited.sort_unstable();
        if !rate_limited.is_empty() {
            items.push(json!({
                "kind": "security_plugin_missing_for_rate_limit",
                "procedures": rate_limited,
                "remediation": "These procedures declare rate_limit, which is provided by SecurityPlugin. Enable the `security` feature on `kxed` and register `SecurityPlugin::new()` on App.",
            }));
        }
    }
    let unsubscribed: Vec<&str> = events
        .iter()
        .filter(|ev| {
            ev.get("subscribers")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        })
        .filter_map(|ev| ev.get("name").and_then(Value::as_str))
        .collect();
    if !unsubscribed.is_empty() {
        items.push(json!({
            "kind": "events_without_on_subscribers",
            "events": unsubscribed,
            "note": "These events have no #[on(..)] subscriber in this binary (expected if they are only pushed over WebSocket / topic broadcast).",
        }));
    }
    let mute_residents: Vec<&str> = residents
        .iter()
        .filter(|res| {
            res.get("messages")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        })
        .filter_map(|res| res.get("name").and_then(Value::as_str))
        .collect();
    if !mute_residents.is_empty() {
        items.push(json!({
            "kind": "residents_without_message_handlers",
            "residents": mute_residents,
            "remediation": "These #[resident] types register no message handlers; annotate each `impl Handles<Message> for Type` with `#[kxed::handles]` (omit if the resident is driven purely by `tick`).",
        }));
    }
    items
}
