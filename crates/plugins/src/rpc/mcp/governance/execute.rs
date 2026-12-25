//! `execute_tools` 实现：支持单条与批量调用、`dry_run` 演练拦截、幂等键与乐观锁版本透传。

use super::{
    EXECUTE_TOOLS_NAME, GovernanceOutcome, SEARCH_TOOLS_NAME, format_app_error, invalid_arguments,
};

const MCP_BATCH_DOMAIN: &[u8] = b"kxed.mcp.batch.v1\0";
const MCP_BATCH_PREFIX: &str = "mcp-batch:";
use crate::rpc::mcp::McpGovernanceConfig;
use kxed_core::IdempotencyKeyHeader;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, Response, StatusCode};
use kxed_runtime::procedure::{
    CONFIRMATION_HEADER, CallMeta, CallRequest, Capabilities, ProcedureDescriptor, ProcedureKind,
    ProcedureRisk, Session, TRANSPORT_UNSUPPORTED, WireOutput, find,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecuteCallInput {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    expected_version: Option<i64>,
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
    dry_run: bool,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    expected_version: Option<i64>,
}

enum SingleOutcome {
    Ok(Value),
    Err(Value),
    Unauthorized(Response),
}

/// 执行经 `search_tools` 发现的一条或多条工具，支持 `dry_run`、`idempotency_key` 与 `expected_version`。
pub(crate) async fn execute_tools(
    session: &Session,
    headers: &HeaderMap,
    config: &McpGovernanceConfig,
    arguments: Value,
) -> GovernanceOutcome {
    let calls = match parse_execute_calls(arguments, config.max_execute_calls()) {
        Ok(calls) => calls,
        Err(message) => return invalid_arguments(&message),
    };
    let api_version = CallMeta::api_version_from_headers(headers);
    if let Err(error) = Session::check_api_version(session.ctx(), api_version) {
        return GovernanceOutcome::Http(error.into_response());
    }
    let header_idempotency = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Arc::<str>::from),
        Err(error) => {
            return GovernanceOutcome::Tool {
                payload: json!({ "error": format_app_error(&error, None) }),
                is_error: true,
            };
        }
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let confirmation = text(CONFIRMATION_HEADER).map(Arc::<str>::from);

    let mut results = Vec::with_capacity(calls.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    // 按原请求顺序记录每个 procedure 签名是否已占用 legacy HTTP 头键：显式键始终照用，首个未冲突隐式条目沿用原键，后续同签名隐式条目再派生。
    let mut legacy_claimed: BTreeSet<String> = BTreeSet::new();

    for (index, call) in calls.into_iter().enumerate() {
        let fallback_idempotency = match (
            call.idempotency_key.as_deref(),
            header_idempotency.as_deref(),
        ) {
            (Some(explicit), Some(base)) => {
                if explicit == base {
                    legacy_claimed.insert(call.name.clone());
                }
                None
            }
            (Some(_), None) | (None, None) => None,
            (None, Some(base)) => {
                if legacy_claimed.insert(call.name.clone()) {
                    Some(Arc::<str>::from(base))
                } else {
                    Some(Arc::<str>::from(crate::idempotency_key::derive_batch_key(
                        MCP_BATCH_DOMAIN,
                        MCP_BATCH_PREFIX,
                        base,
                        index,
                    )))
                }
            }
        };
        match run_single_call(
            session,
            &call,
            fallback_idempotency,
            api_version,
            confirmation.clone(),
        )
        .await
        {
            SingleOutcome::Unauthorized(response) if results.is_empty() => {
                return GovernanceOutcome::Http(response);
            }
            SingleOutcome::Unauthorized(_) => {
                failed += 1;
                results.push(json!({
                    "name": call.name,
                    "ok": false,
                    "dry_run": call.dry_run,
                    "error": {
                        "code": "unauthorized",
                        "status": 401,
                        "message": "authentication is required",
                    },
                }));
            }
            SingleOutcome::Ok(value) => {
                succeeded += 1;
                results.push(json!({
                    "name": call.name,
                    "ok": true,
                    "dry_run": call.dry_run,
                    "result": value,
                }));
            }
            SingleOutcome::Err(error) => {
                failed += 1;
                results.push(json!({
                    "name": call.name,
                    "ok": false,
                    "dry_run": call.dry_run,
                    "error": error,
                }));
            }
        }
    }

    GovernanceOutcome::Tool {
        payload: json!({
            "results": results,
            "succeeded": succeeded,
            "failed": failed,
        }),
        is_error: failed > 0,
    }
}

async fn run_single_call(
    session: &Session,
    call: &ExecuteCallInput,
    header_idempotency: Option<Arc<str>>,
    api_version: Option<u32>,
    confirmation: Option<Arc<str>>,
) -> SingleOutcome {
    if matches!(call.name.as_str(), SEARCH_TOOLS_NAME | EXECUTE_TOOLS_NAME) {
        return SingleOutcome::Err(json!({
            "code": "rpc_invalid",
            "status": 400,
            "message": format!("meta-tool `{}` cannot be invoked inside `{EXECUTE_TOOLS_NAME}`", call.name),
        }));
    }
    let Some(registration) = find(&call.name).filter(|entry| !entry.descriptor.internal) else {
        return SingleOutcome::Err(json!({
            "code": "not_found",
            "status": 404,
            "message": format!("tool `{}` not found", call.name),
        }));
    };
    let descriptor = registration.descriptor;
    if descriptor.stream {
        return SingleOutcome::Err(json!({
            "code": TRANSPORT_UNSUPPORTED.code,
            "status": 400,
            "message": "this procedure is a subscription; MCP exports value calls only",
        }));
    }
    if let Some(rejected) = check_dry_run_support(descriptor, call.dry_run) {
        return SingleOutcome::Err(rejected);
    }
    let idempotency_key = match &call.idempotency_key {
        Some(raw) => match IdempotencyKeyHeader::check_client_key(raw) {
            Ok(valid) => Some(Arc::<str>::from(valid)),
            Err(error) => {
                return SingleOutcome::Err(format_app_error(&error, call.expected_version));
            }
        },
        None => header_idempotency,
    };
    let meta = CallMeta {
        idempotency_key,
        api_version,
        confirmation,
        transport: Capabilities::MCP.name,
    };
    let arguments = call.arguments.clone().unwrap_or_else(|| json!({}));
    let request = CallRequest::new(call.name.clone(), arguments)
        .with_meta(meta)
        .with_dry_run(call.dry_run)
        .with_expected_version(call.expected_version);
    match session.call(request).await {
        Ok(WireOutput::Value(value)) => SingleOutcome::Ok(value),
        Ok(WireOutput::Stream(_)) => SingleOutcome::Err(json!({
            "code": TRANSPORT_UNSUPPORTED.code,
            "status": 400,
            "message": "this procedure is a subscription; MCP exports value calls only",
        })),
        Err(error) if error.status() == StatusCode::UNAUTHORIZED => {
            SingleOutcome::Unauthorized(error.into_response())
        }
        Err(error) => SingleOutcome::Err(format_app_error(&error, call.expected_version)),
    }
}

fn check_dry_run_support(descriptor: &ProcedureDescriptor, dry_run: bool) -> Option<Value> {
    if !dry_run || descriptor.governance.supports_dry_run {
        return None;
    }
    if descriptor.kind != ProcedureKind::Mutation {
        return None;
    }
    let message = if descriptor.governance.risk == ProcedureRisk::High {
        format!(
            "high-risk tool `{}` does not support dry_run preview; verify all arguments carefully and call with dry_run=false when ready",
            descriptor.name
        )
    } else {
        format!(
            "tool `{}` does not support dry_run preview",
            descriptor.name
        )
    };
    Some(json!({
        "code": "rpc_dry_run_unsupported",
        "status": 400,
        "message": message,
        "risk": descriptor.governance.risk.as_str(),
        "supports_dry_run": false,
        "hint": "dry_run is not supported by this mutation; invoke without dry_run to execute directly",
    }))
}

fn parse_execute_calls(
    arguments: Value,
    max_calls: usize,
) -> Result<Vec<ExecuteCallInput>, String> {
    let parsed: ExecuteToolsInput = serde_json::from_value(arguments)
        .map_err(|error| format!("invalid execute_tools arguments: {error}"))?;
    match (parsed.calls, parsed.name) {
        (Some(_), Some(_)) => {
            Err("provide either `calls` array or a single top-level `name`, not both".to_owned())
        }
        (Some(calls), None) => {
            if calls.is_empty() {
                return Err("`calls` must contain at least one tool invocation".to_owned());
            }
            if calls.len() > max_calls {
                return Err(format!(
                    "`calls` count {} exceeds governance limit {max_calls}",
                    calls.len()
                ));
            }
            Ok(calls)
        }
        (None, Some(name)) => Ok(vec![ExecuteCallInput {
            name,
            arguments: parsed.arguments,
            dry_run: parsed.dry_run,
            idempotency_key: parsed.idempotency_key,
            expected_version: parsed.expected_version,
        }]),
        (None, None) => Err("execute_tools requires `calls` or a tool `name`".to_owned()),
    }
}
