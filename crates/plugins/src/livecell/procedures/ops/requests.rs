//! 请求记录页的 procedure：持有进程最近的业务请求，新的在前，详情带 SQL 语句形状与 WARN 以上日志。只读，没有动作。

use super::operator::{app_err, require_operator};
use kxed_core::{AppCtx, AppErr, Collection, PageLinks, PageMeta};
use kxed_livecell::fly::ops::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};
use kxed_livecell::sdui::widgets::iso_utc;
use kxed_runtime::procedure::{query, ListInput, SortDirection, SortKey};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

const SORTED_CURSOR_PREFIX: &str = "idx:";
const MAX_SORTED_REQUESTS: usize = 4_096;
const REQUEST_SCAN_BATCH: usize = 512;

#[derive(Serialize, Deserialize, kxed_core::garde::Validate, kxed_core::utoipa::ToSchema)]
pub(super) struct Target {
    #[garde(skip)]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(super) struct StatementView {
    sql: String,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    count: u64,
    elapsed_ms: f64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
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
    pub(super) id: String,
    request_id: String,
    method: String,
    route: String,
    status: u16,
    status_class: String,
    started_at: String,
    elapsed_ms: f64,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
    statement_count: u64,
    statement_elapsed_ms: f64,
    statements: Vec<StatementView>,
    logs: Vec<LogView>,
    #[schema(maximum = 9_007_199_254_740_991_u64)]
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestSortCol {
    StartedAt,
    ElapsedMs,
    StatementCount,
    StatementElapsedMs,
}

fn parse_sort(keys: &[SortKey]) -> Result<Vec<(RequestSortCol, SortDirection)>, AppErr> {
    if keys.is_empty() {
        return Ok(vec![(RequestSortCol::StartedAt, SortDirection::Descending)]);
    }
    let mut parsed = Vec::with_capacity(keys.len());
    for key in keys {
        let col = match key.column.as_str() {
            "started_at" => RequestSortCol::StartedAt,
            "elapsed_ms" => RequestSortCol::ElapsedMs,
            "statement_count" => RequestSortCol::StatementCount,
            "statement_elapsed_ms" => RequestSortCol::StatementElapsedMs,
            other => {
                return Err(AppErr::unprocessable(format!(
                    "requests cannot be sorted by `{other}`"
                )));
            }
        };
        parsed.push((col, key.direction));
    }
    Ok(parsed)
}

fn sort_requests(rows: &mut [InspectedRequest], sorts: &[(RequestSortCol, SortDirection)]) {
    let tie_dir = sorts
        .first()
        .map_or(SortDirection::Descending, |(_, dir)| *dir);
    rows.sort_by(|a, b| {
        for &(col, dir) in sorts {
            let ord = match col {
                RequestSortCol::StartedAt => a.started_at.cmp(&b.started_at),
                RequestSortCol::ElapsedMs => a.elapsed.cmp(&b.elapsed),
                RequestSortCol::StatementCount => a.statement_count.cmp(&b.statement_count),
                RequestSortCol::StatementElapsedMs => a.statement_elapsed.cmp(&b.statement_elapsed),
            };
            let ord = if dir == SortDirection::Descending {
                ord.reverse()
            } else {
                ord
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        let tie = a.id.cmp(&b.id);
        if tie_dir == SortDirection::Descending {
            tie.reverse()
        } else {
            tie
        }
    });
}

/// 进程内环形缓冲条数极少：拉取快照后按请求排序键稳定排序并游标切片；默认倒序仍兼容既有数字 id 游标。
#[query(name = "ops.requests.list")]
pub(super) async fn list(
    ctx: &AppCtx,
    input: ListInput,
) -> Result<Collection<RequestView>, AppErr> {
    require_operator(ctx).await?;
    let limit = input.per_page_within(100) as usize;
    let sorts = parse_sort(&input.sort)?;
    let log = log(ctx)?;
    let default_desc = sorts.as_slice() == [(RequestSortCol::StartedAt, SortDirection::Descending)];
    if default_desc {
        if let Some(raw) = input
            .after
            .as_deref()
            .filter(|cursor| !cursor.starts_with(SORTED_CURSOR_PREFIX))
        {
            let before = raw
                .parse::<u64>()
                .map_err(|_| AppErr::unprocessable("the request cursor is not a number"))?;
            let mut requests = log
                .requests(Some(before), limit + 1)
                .await
                .map_err(app_err)?;
            let has_more = requests.len() > limit;
            let next_cursor = has_more.then(|| {
                requests.truncate(limit);
                requests.last().map(|request| request.id.to_string())
            });
            return Ok(Collection {
                data: requests.iter().map(view).collect(),
                meta: PageMeta::Cursor {
                    limit: limit as u64,
                    next_cursor: next_cursor.flatten(),
                    has_more,
                },
                links: PageLinks::default(),
            });
        }
    }
    let offset = match input.after.as_deref() {
        None => 0,
        Some(raw) => raw
            .strip_prefix(SORTED_CURSOR_PREFIX)
            .and_then(|num| num.parse::<usize>().ok())
            .ok_or_else(|| AppErr::unprocessable("the request cursor is invalid"))?,
    };
    let mut collected = Vec::new();
    let mut before: Option<u64> = None;
    while collected.len() < MAX_SORTED_REQUESTS {
        let batch = (MAX_SORTED_REQUESTS - collected.len()).min(REQUEST_SCAN_BATCH);
        let chunk = log.requests(before, batch).await.map_err(app_err)?;
        let last_id = chunk.last().map(|item| item.id);
        let full = chunk.len() == batch;
        collected.extend(chunk);
        match last_id {
            Some(id) if full && collected.len() < MAX_SORTED_REQUESTS => before = Some(id),
            _ => break,
        }
    }
    sort_requests(&mut collected, &sorts);
    let end = (offset + limit).min(collected.len());
    let has_more = end < collected.len();
    let slice = if offset < collected.len() {
        &collected[offset..end]
    } else {
        &[]
    };
    Ok(Collection {
        data: slice.iter().map(view).collect(),
        meta: PageMeta::Cursor {
            limit: limit as u64,
            next_cursor: has_more.then(|| format!("{SORTED_CURSOR_PREFIX}{end}")),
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
