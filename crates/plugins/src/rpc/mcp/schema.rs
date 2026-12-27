//! MCP `tools/list` 描述生成与 `inputSchema` `$defs` 规范化重写。

use super::McpGovernanceConfig;
use super::governance::{EXECUTE_TOOLS_NAME, SEARCH_TOOLS_NAME};
use kxed_runtime::procedure::public_list;
use kxed_runtime::procedure::schema::{self, SchemaSet};
use serde_json::{Map, Value, json};

/// 平铺模式：每个对外的值调用 procedure 一个 tool；subscription 不导出，`internal` 不进名单。
pub(crate) fn flat_tools() -> Value {
    let tools: Vec<Value> = public_list()
        .into_iter()
        .filter(|descriptor| !descriptor.stream)
        .map(|descriptor| {
            json!({
                "name": descriptor.name,
                "description": descriptor.description.trim(),
                "inputSchema": input_schema(descriptor.input),
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// 治理模式：精简暴露 `search_tools` 与 `execute_tools` 两个元工具以降低大模型上下文开销。
pub(crate) fn governance_tools(config: &McpGovernanceConfig) -> Value {
    let max_limit = config.max_search_limit();
    let max_calls = config.max_execute_calls();
    json!({
        "tools": [
            {
                "name": SEARCH_TOOLS_NAME,
                "description": "Search available tools visible to the current caller by keyword, group or risk level. Set include_schema=true to fetch full inputSchema on demand.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Case-insensitive keyword matched against tool name, group and description."
                        },
                        "group": {
                            "type": "string",
                            "description": "Exact governance group name to filter by."
                        },
                        "risk": {
                            "type": "string",
                            "enum": ["low", "medium", "high"],
                            "description": "Risk level filter."
                        },
                        "include_schema": {
                            "type": "boolean",
                            "default": false,
                            "description": "Include full JSON Schema for each matched tool when true."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": max_limit,
                            "description": "Maximum number of tools to return."
                        }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": EXECUTE_TOOLS_NAME,
                "description": "Execute one tool (top-level name) or a batch (calls array) discovered via search_tools. In batch mode, top-level dry_run=true forces dry-run preview across all calls and rejects any item with dry_run=false; expected_version, idempotency_key and arguments must be set per call.",
                "inputSchema": execute_tools_input_schema(max_calls)
            }
        ]
    })
}

fn execute_tools_input_schema(max_calls: usize) -> Value {
    let call_item_schema = json!({
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": { "type": "string" },
            "arguments": { "type": "object" },
            "dry_run": { "type": "boolean" },
            "idempotency_key": { "type": "string" },
            "expected_version": { "type": "integer" }
        },
        "additionalProperties": false
    });
    let calls_property = json!({
        "type": "array",
        "minItems": 1,
        "maxItems": max_calls,
        "description": "Batch invocations. Do not combine with top-level name, arguments, idempotency_key or expected_version.",
        "items": call_item_schema
    });
    let top_dry_run_property = json!({
        "type": "boolean",
        "description": "Preview without executing writes. When used with calls and set to true, every item runs in dry_run mode and any item with dry_run=false rejects the whole batch."
    });
    json!({
        "type": "object",
        "properties": {
            "calls": calls_property,
            "name": {
                "type": "string",
                "description": "Single-call tool name. Mutually exclusive with calls."
            },
            "arguments": {
                "type": "object",
                "description": "Single-call arguments. For batch mode, set arguments on each item inside calls."
            },
            "dry_run": top_dry_run_property,
            "idempotency_key": {
                "type": "string",
                "description": "Single-call idempotency key. For batch mode, set idempotency_key on each item inside calls."
            },
            "expected_version": {
                "type": "integer",
                "description": "Single-call optimistic-lock version. For batch mode, set expected_version on each item inside calls."
            }
        },
        "additionalProperties": false,
        "oneOf": [
            {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "arguments": { "type": "object" },
                    "dry_run": { "type": "boolean" },
                    "idempotency_key": { "type": "string" },
                    "expected_version": { "type": "integer" }
                },
                "additionalProperties": false
            },
            {
                "type": "object",
                "required": ["calls"],
                "properties": {
                    "calls": calls_property,
                    "dry_run": top_dry_run_property
                },
                "additionalProperties": false
            }
        ]
    })
}

/// input 的 schema 原样给出，`$ref` 从 describe 的 components 改到 `$defs`。
pub(crate) fn input_schema(source: fn() -> Value) -> Value {
    match schema::normalize(&source()) {
        Ok(set) => rewrite(set),
        Err(_) => json!({ "type": "object" }),
    }
}

fn rewrite(mut set: SchemaSet) -> Value {
    let mut root = std::mem::replace(&mut set.root, Value::Null);
    // MCP 客户端直接读 `inputSchema.properties`：根是单个 `$ref` 时把目标定义展开成根，其余类型留在 `$defs`。
    let inlined = root
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
        .map(str::to_owned);
    if let Some(name) = &inlined
        && let Some(definition) = set.types.remove(name)
    {
        root = definition;
    }
    rewrite_refs(&mut root);
    for definition in set.types.values_mut() {
        rewrite_refs(definition);
    }
    if !set.types.is_empty() {
        let mut defs = Map::new();
        for (name, definition) in set.types {
            defs.insert(name, definition);
        }
        if let Some(map) = root.as_object_mut() {
            map.insert("$defs".to_owned(), Value::Object(defs));
        }
    }
    root
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(entries) => {
            if let Some(Value::String(reference)) = entries.get_mut("$ref")
                && let Some(name) = reference.strip_prefix("#/components/schemas/")
            {
                *reference = format!("#/$defs/{name}");
            }
            for nested in entries.values_mut() {
                rewrite_refs(nested);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}
