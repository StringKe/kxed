//! `search_tools` 实现：按关键词、分组、风险档位与当前调用者实际权限过滤工具清单。

use super::{GovernanceOutcome, format_app_error, invalid_arguments};
use crate::rpc::mcp::McpGovernanceConfig;
use crate::rpc::mcp::schema::input_schema;
use futures_util::stream::{self, StreamExt as _};
use kxed_runtime::procedure::{ProcedureDescriptor, ProcedureRisk, Session, public_list};
use serde::Deserialize;
use serde_json::{Map, Value, json};

const AUTH_CONCURRENCY: usize = 16;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SearchToolsInput {
    query: Option<String>,
    group: Option<String>,
    risk: Option<String>,
    include_schema: bool,
    limit: Option<usize>,
}

/// 按关键词、分组、风险档位与当前调用者实际权限搜索对外非流式 procedure。
pub(crate) async fn search_tools(
    session: &Session,
    config: &McpGovernanceConfig,
    arguments: Value,
) -> GovernanceOutcome {
    let input: SearchToolsInput = match serde_json::from_value(arguments) {
        Ok(input) => input,
        Err(error) => {
            return invalid_arguments(&format!("invalid search_tools arguments: {error}"));
        }
    };
    let risk_filter = match input.risk.as_deref() {
        Some(raw) => match ProcedureRisk::parse(raw) {
            Some(risk) => Some(risk),
            None => {
                return invalid_arguments(
                    "invalid risk filter; expected \"low\", \"medium\" or \"high\"",
                );
            }
        },
        None => None,
    };
    let query = input
        .query
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_ascii_lowercase);
    let group = input
        .group
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let limit = input
        .limit
        .unwrap_or_else(|| config.default_search_limit())
        .clamp(1, config.max_search_limit());

    let futs: Vec<_> = public_list()
        .into_iter()
        .filter(|descriptor| {
            !descriptor.stream && matches_filters(descriptor, query.as_deref(), group, risk_filter)
        })
        .map(|descriptor| check_admit(session, descriptor))
        .collect();
    let mut checks = stream::iter(futs).buffered(AUTH_CONCURRENCY);
    let mut visible = Vec::new();
    while let Some(res) = checks.next().await {
        match res {
            Ok(Some(descriptor)) => visible.push(descriptor),
            Ok(None) => {}
            Err(error) => {
                return GovernanceOutcome::Tool {
                    payload: json!({ "error": format_app_error(&error, None) }),
                    is_error: true,
                };
            }
        }
    }
    let total = visible.len();
    let truncated = total > limit;
    let tools: Vec<Value> = visible
        .into_iter()
        .take(limit)
        .map(|descriptor| summarize_tool(descriptor, config, input.include_schema))
        .collect();
    GovernanceOutcome::Tool {
        payload: json!({
            "tools": tools,
            "total": total,
            "truncated": truncated,
        }),
        is_error: false,
    }
}

async fn check_admit(
    session: &Session,
    descriptor: &'static ProcedureDescriptor,
) -> Result<Option<&'static ProcedureDescriptor>, kxed_core::AppErr> {
    let admitted = session.admit_many(descriptor.name, Vec::new()).await?;
    Ok((admitted.first().copied() == Some(true)).then_some(descriptor))
}

fn matches_filters(
    descriptor: &ProcedureDescriptor,
    query: Option<&str>,
    group: Option<&str>,
    risk: Option<ProcedureRisk>,
) -> bool {
    if let Some(expected_group) = group {
        if descriptor.governance.group != Some(expected_group) {
            return false;
        }
    }
    if let Some(expected_risk) = risk {
        if descriptor.governance.risk != expected_risk {
            return false;
        }
    }
    if let Some(needle) = query {
        let in_name = descriptor.name.to_ascii_lowercase().contains(needle);
        let in_desc = descriptor.description.to_ascii_lowercase().contains(needle);
        let in_group = descriptor
            .governance
            .group
            .is_some_and(|group_name| group_name.to_ascii_lowercase().contains(needle));
        if !in_name && !in_desc && !in_group {
            return false;
        }
    }
    true
}

fn summarize_tool(
    descriptor: &ProcedureDescriptor,
    config: &McpGovernanceConfig,
    include_schema: bool,
) -> Value {
    let mut entry = Map::new();
    entry.insert("name".to_owned(), Value::String(descriptor.name.to_owned()));
    entry.insert(
        "kind".to_owned(),
        Value::String(descriptor.kind.as_str().to_owned()),
    );
    entry.insert(
        "description".to_owned(),
        Value::String(descriptor.description.trim().to_owned()),
    );
    if let Some(group) = descriptor.governance.group {
        entry.insert("group".to_owned(), Value::String(group.to_owned()));
    }
    entry.insert(
        "risk".to_owned(),
        Value::String(descriptor.governance.risk.as_str().to_owned()),
    );
    entry.insert(
        "supports_dry_run".to_owned(),
        Value::Bool(descriptor.governance.supports_dry_run),
    );
    entry.insert("idempotent".to_owned(), Value::Bool(descriptor.idempotent));
    let dry_run_recommended = config.should_advise_dry_run_on_high_risk()
        && descriptor.governance.risk == ProcedureRisk::High
        && descriptor.governance.supports_dry_run;
    entry.insert(
        "dry_run_recommended".to_owned(),
        Value::Bool(dry_run_recommended),
    );
    if include_schema {
        entry.insert("inputSchema".to_owned(), input_schema(descriptor.input));
    }
    Value::Object(entry)
}
