//! 请求记录页的 procedure：持有进程最近的业务请求，新的在前，详情带 SQL 语句形状与 WARN 以上日志。只读，没有动作。

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};
use kxed_livecell::sdui::widgets::iso_utc;
use kxed_runtime::procedure::{query, ListInput};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct Target {
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct StatementView {
    sql: String,
    count: u64,
    elapsed_ms: f64,
    failures: u64,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct LogView {
    level: String,
    target: String,
    message: String,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct RequestView {
    id: String,
    request_id: String,
    method: String,
    route: String,
    status: u16,
    status_class: String,
    started_at: String,
    elapsed_ms: f64,
    statement_count: u64,
    statement_elapsed_ms: f64,
    statements: Vec<StatementView>,
    logs: Vec<LogView>,
    logs_omitted: u64,
}

/// 列表与详情都只给运维；没有新建、编辑与删除。
#[query(name = "ops.requests.access")]
pub(super) async fn access(ctx: &AppCtx, input: Target) -> Result<Vec<String>, AppErr> {
    match super::operator::allows(ctx).await? {
        true if input.id.is_none() => Ok(vec!["list".to_owned()]),
        true => Ok(vec!["view".to_owned()]),
        false => Ok(Vec::new()),
    }
}

/// 游标是上一页最后一条的 id，多取一条判断还有没有下一页。
#[query(name = "ops.requests.list")]
pub(super) async fn list(
    ctx: &AppCtx,
    input: ListInput,
) -> Result<Collection<RequestView>, AppErr> {
    require_operator(ctx).await?;
    let before = input
        .after
        .as_deref()
        .map(|cursor| {
            cursor
                .parse::<u64>()
                .map_err(|_| AppErr::unprocessable("the request cursor is not a number"))
        })
        .transpose()?;
    let limit = input.per_page_within(100) as usize;
    let mut requests = log(ctx)?
        .requests(before, limit + 1)
        .await
        .map_err(app_err)?;
    let has_more = requests.len() > limit;
    let next_cursor = has_more.then(|| {
        requests.truncate(limit);
        requests.last().map(|request| request.id.to_string())
    });
    Ok(Collection {
        data: requests.iter().map(view).collect(),
        meta: PageMeta::Cursor {
            limit: limit as u64,
            next_cursor: next_cursor.flatten(),
            has_more,
        },
        links: PageLinks::default(),
    })
}

#[query(name = "ops.requests.find")]
pub(super) async fn find(ctx: &AppCtx, input: Target) -> Result<RequestView, AppErr> {
    require_operator(ctx).await?;
    let id = input
        .id
        .ok_or_else(|| AppErr::unprocessable("the request procedure needs an id"))?
        .parse::<u64>()
        .map_err(|_| AppErr::not_found())?;
    let request = log(ctx)?
        .request(id)
        .await
        .map_err(app_err)?
        .ok_or_else(AppErr::not_found)?;
    Ok(view(&request))
}

fn log(ctx: &AppCtx) -> Result<Arc<dyn RequestLog>, AppErr> {
    let state = ctx
        .state::<Arc<dyn RequestLog>>()
        .ok_or_else(|| AppErr::internal("the request log is not registered"))?;
    Ok((*state).clone())
}

fn view(request: &InspectedRequest) -> RequestView {
    RequestView {
        id: request.id.to_string(),
        request_id: request.request_id.clone(),
        method: request.method.clone(),
        route: request.route.clone(),
        status: request.status,
        status_class: format!("{}xx", request.status / 100),
        started_at: iso_utc(request.started_at),
        elapsed_ms: in_milliseconds(request.elapsed),
        statement_count: request.statement_count,
        statement_elapsed_ms: in_milliseconds(request.statement_elapsed),
        statements: request.statements.iter().map(statement).collect(),
        logs: request.logs.iter().map(log_row).collect(),
        logs_omitted: request.logs_omitted,
    }
}

fn statement(statement: &InspectedStatement) -> StatementView {
    StatementView {
        sql: statement.sql.clone(),
        count: statement.count,
        elapsed_ms: in_milliseconds(statement.elapsed),
        failures: statement.failures,
    }
}

fn log_row(log: &InspectedLog) -> LogView {
    LogView {
        level: log.level.clone(),
        target: log.target.clone(),
        message: log.message.clone(),
    }
}

fn in_milliseconds(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0
}
