//! `execute_tools` 参数解析与批量 `dry_run` / 顶层字段约束校验。

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecuteCallInput {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    dry_run: Option<bool>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    expected_version: Option<i64>,
}

pub(super) struct ResolvedExecuteCall {
    pub(super) name: String,
    pub(super) arguments: Option<Value>,
    pub(super) dry_run: bool,
    pub(super) idempotency_key: Option<String>,
    pub(super) expected_version: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecuteToolsInput {
    #[serde(default)]
    calls: Option<Vec<ExecuteCallInput>>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    dry_run: Option<bool>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    expected_version: Option<i64>,
}

pub(super) fn parse_execute_calls(
    arguments: Value,
    max_calls: usize,
) -> Result<Vec<ResolvedExecuteCall>, String> {
    let parsed: ExecuteToolsInput = serde_json::from_value(arguments)
        .map_err(|error| format!("invalid execute_tools arguments: {error}"))?;
    match (parsed.calls, parsed.name) {
        (Some(_), Some(_)) => {
            Err("provide either `calls` array or a single top-level `name`, not both".to_owned())
        }
        (Some(calls), None) => resolve_batch_calls(
            calls,
            max_calls,
            parsed.dry_run.unwrap_or(false),
            parsed.arguments.is_some(),
            parsed.idempotency_key.is_some(),
            parsed.expected_version.is_some(),
        ),
        (None, Some(name)) => Ok(vec![ResolvedExecuteCall {
            name,
            arguments: parsed.arguments,
            dry_run: parsed.dry_run.unwrap_or(false),
            idempotency_key: parsed.idempotency_key,
            expected_version: parsed.expected_version,
        }]),
        (None, None) => Err("execute_tools requires `calls` or a tool `name`".to_owned()),
    }
}

fn resolve_batch_calls(
    calls: Vec<ExecuteCallInput>,
    max_calls: usize,
    batch_dry_run: bool,
    has_top_arguments: bool,
    has_top_idempotency_key: bool,
    has_top_expected_version: bool,
) -> Result<Vec<ResolvedExecuteCall>, String> {
    let mut misplaced = Vec::new();
    if has_top_arguments {
        misplaced.push("`arguments`");
    }
    if has_top_idempotency_key {
        misplaced.push("`idempotency_key`");
    }
    if has_top_expected_version {
        misplaced.push("`expected_version`");
    }
    if !misplaced.is_empty() {
        return Err(format!(
            "top-level {} cannot be used with `calls`; specify them on each item inside `calls`",
            misplaced.join(", ")
        ));
    }
    if calls.is_empty() {
        return Err("`calls` must contain at least one tool invocation".to_owned());
    }
    if calls.len() > max_calls {
        return Err(format!(
            "`calls` count {} exceeds governance limit {max_calls}",
            calls.len()
        ));
    }
    let mut resolved = Vec::with_capacity(calls.len());
    for (index, call) in calls.into_iter().enumerate() {
        let dry_run = if batch_dry_run {
            if call.dry_run == Some(false) {
                return Err(format!(
                    "top-level `dry_run=true` applies to the entire batch; call at index {index} (`{}`) cannot set `dry_run=false`",
                    call.name
                ));
            }
            true
        } else {
            call.dry_run.unwrap_or(false)
        };
        resolved.push(ResolvedExecuteCall {
            name: call.name,
            arguments: call.arguments,
            dry_run,
            idempotency_key: call.idempotency_key,
            expected_version: call.expected_version,
        });
    }
    Ok(resolved)
}
