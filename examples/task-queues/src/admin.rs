//! 积压与死信运维路由。重放与清理会改写 Task 记录，全部路由都要求 `Authorization: Bearer <token>`。

use crate::config::{token_error, TaskQueuesConfig};
use kxed::axum::http::{header::AUTHORIZATION, HeaderMap};
use kxed::config::ConfigError;
use kxed::http::Router;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::{DeadLetterCursor, DeadLetterQuery, TaskId, TaskService};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// 与 `TaskService::dead_letters` 和 `purge_dead` 的单页上限一致。
const MAX_PAGE: usize = 256;

/// 空串会让不带 `Authorization` 的请求通过比较，过短的 token 可被穷举。
pub(crate) const MIN_TOKEN_BYTES: usize = 16;

pub(crate) struct AdminToken(Arc<TaskQueuesConfig>);

impl AdminToken {
    pub(crate) fn new(config: Arc<TaskQueuesConfig>) -> Result<Self, ConfigError> {
        if config.admin_token.expose_secret().len() < MIN_TOKEN_BYTES {
            return Err(token_error("admin_token must be set and"));
        }
        Ok(Self(config))
    }
}

pub(crate) fn routes(router: &mut Router) {
    router
        .route("/admin/tasks/backlog", get(backlog))
        .route("/admin/tasks/dead", get(list_dead))
        .route("/admin/tasks/dead/{id}/requeue", post(requeue_dead))
        .route("/admin/tasks/dead/purge", post(purge_dead));
}

#[derive(Deserialize)]
struct DeadParams {
    name: Option<String>,
    after_ms: Option<i64>,
    after_id: Option<String>,
    limit: Option<usize>,
}

/// 按死信时刻升序分页；响应里的 `next` 原样作为下一页的 `after_ms` 与 `after_id`。
async fn list_dead(
    ctx: AppCtx,
    headers: HeaderMap,
    Query(params): Query<DeadParams>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let limit = params.limit.unwrap_or(64);
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(AppErr::bad_request("limit must be 1..=256"));
    }
    let after = match (params.after_ms, params.after_id) {
        (Some(dead_unix_millis), Some(id)) => Some(DeadLetterCursor {
            dead_unix_millis,
            id: id.parse::<TaskId>()?,
        }),
        (None, None) => None,
        _ => return Err(AppErr::bad_request("after_ms and after_id go together")),
    };
    let query = DeadLetterQuery {
        name: params.name,
        after,
        limit,
    };
    let page = ctx
        .require_state::<TaskService>()?
        .dead_letters(query)
        .await?;
    let letters: Vec<Value> = page
        .letters
        .iter()
        .map(|letter| {
            json!({
                "id": letter.id.to_string(),
                "name": letter.name,
                "version": letter.version,
                "dead_at_ms": letter
                    .dead_at
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |at| u64::try_from(at.as_millis()).unwrap_or(u64::MAX)),
                "failure": letter.failure.as_ref().map(
                    |failure| json!({ "code": failure.code, "message": failure.message }),
                ),
            })
        })
        .collect();
    let next = page.next.map(
        |cursor| json!({ "after_ms": cursor.dead_unix_millis, "after_id": cursor.id.to_string() }),
    );
    Ok(Json(json!({ "letters": letters, "next": next })))
}

/// 每个声明在共享存储里未结束的条数与按状态的细分，全部进程读到同一结果；死信是终态，不计入。
async fn backlog(ctx: AppCtx, headers: HeaderMap) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let backlog = ctx.require_state::<TaskService>()?.backlog().await?;
    let entries: Vec<Value> = backlog
        .iter()
        .map(|entry| {
            json!({
                "name": entry.name,
                "version": entry.version,
                "unfinished": entry.unfinished,
                "scheduled": entry.scheduled,
                "queued": entry.queued,
                "running": entry.running,
                "mapping": entry.mapping,
                "waiting_children": entry.waiting_children,
                "reducing": entry.reducing,
            })
        })
        .collect();
    Ok(Json(json!({ "backlog": entries })))
}

/// 用同一声明与输入接纳新 Task，旧 id 此后查不到；返回新 id。
async fn requeue_dead(
    ctx: AppCtx,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let id = id.parse::<TaskId>()?;
    let requeued = ctx.require_state::<TaskService>()?.requeue_dead(id).await?;
    Ok(Json(json!({ "task_id": requeued.to_string() })))
}

#[derive(Deserialize)]
struct PurgeRequest {
    ids: Vec<String>,
}

async fn purge_dead(
    ctx: AppCtx,
    headers: HeaderMap,
    Json(request): Json<PurgeRequest>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    if request.ids.is_empty() || request.ids.len() > MAX_PAGE {
        return Err(AppErr::bad_request("ids must hold 1..=256 task ids"));
    }
    let ids = request
        .ids
        .iter()
        .map(|id| id.parse::<TaskId>())
        .collect::<Result<Vec<_>, _>>()?;
    let purged = ctx.require_state::<TaskService>()?.purge_dead(ids).await?;
    Ok(Json(json!({ "purged": purged })))
}

fn authorize(ctx: &AppCtx, headers: &HeaderMap) -> Result<(), AppErr> {
    let expected = ctx.require_state::<AdminToken>()?;
    let presented = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let expected = expected.0.admin_token.expose_secret().as_bytes();
    if constant_time_eq(presented.as_bytes(), expected) {
        Ok(())
    } else {
        Err(AppErr::new(
            StatusCode::UNAUTHORIZED,
            "admin bearer token is required",
        ))
    }
}

/// 逐字节比较全部内容，耗时不随第一个不同字节的位置变化。
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}
