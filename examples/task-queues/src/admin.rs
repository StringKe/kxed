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
        .route("/admin/tasks/dead/requeue", post(requeue_page))
        .route("/admin/tasks/dead/{id}/requeue", post(requeue_dead))
        .route("/admin/tasks/dead/purge", post(purge_dead));
}

/// 列表与按页重放共用的查询参数；`after` 原样取上一次响应里的 `next`。
#[derive(Deserialize)]
struct DeadParams {
    name: Option<String>,
    after: Option<DeadLetterCursor>,
    limit: Option<usize>,
}

impl From<DeadParams> for DeadLetterQuery {
    fn from(params: DeadParams) -> Self {
        Self {
            name: params.name,
            after: params.after,
            limit: params.limit.unwrap_or(64),
        }
    }
}

/// 按死信时刻升序分页。`limit` 越界时框架返回 400 `task_invalid_page`。
async fn list_dead(
    ctx: AppCtx,
    headers: HeaderMap,
    Query(params): Query<DeadParams>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let page = ctx
        .require_state::<TaskService>()?
        .dead_letters(params.into())
        .await?;
    let letters: Vec<Value> = page
        .letters
        .iter()
        .map(|letter| {
            json!({
                "id": letter.id,
                "name": letter.name,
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
    Ok(Json(json!({ "letters": letters, "next": page.next })))
}

/// 重放一页死信，单次调用耗时有上界；`next` 不为 `null` 时客户端带上它再调一次，直到这一轮处理完。
/// 第一页由存储时钟定下这一轮，重放后再次失败的记录留到下一轮。
async fn requeue_page(
    ctx: AppCtx,
    headers: HeaderMap,
    Query(params): Query<DeadParams>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let replay = ctx
        .require_state::<TaskService>()?
        .requeue_dead_letters(params.into())
        .await?;
    let requeued: Vec<Value> = replay
        .requeued
        .iter()
        .map(|(id, task_id)| json!({ "id": id, "task_id": task_id }))
        .collect();
    let failed: Vec<Value> = replay
        .failed
        .iter()
        .map(|(id, error)| json!({ "id": id, "code": error.code(), "message": error.to_string() }))
        .collect();
    Ok(Json(
        json!({ "requeued": requeued, "failed": failed, "next": replay.next }),
    ))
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
    Path(id): Path<TaskId>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let requeued = ctx.require_state::<TaskService>()?.requeue_dead(id).await?;
    Ok(Json(json!({ "task_id": requeued })))
}

#[derive(Deserialize)]
struct PurgeRequest {
    ids: Vec<TaskId>,
}

/// 一次至多 256 个 id，超出时框架返回 400 `task_invalid_page`。
async fn purge_dead(
    ctx: AppCtx,
    headers: HeaderMap,
    Json(request): Json<PurgeRequest>,
) -> Result<Json<Value>, AppErr> {
    authorize(&ctx, &headers)?;
    let purged = ctx
        .require_state::<TaskService>()?
        .purge_dead(request.ids)
        .await?;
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
