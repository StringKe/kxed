//! Cron 控制面的 HTTP 表面。schedule id 由内容派生，因此同一份计划在任意进程上
//! 创建都得到同一个 id；取消也可以由非创建者发起。

use crate::access::Operator;
use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{CronCancelOutcome, CronScheduleId, TaskService};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

/// 每秒一次是 6 段表达式（秒 分 时 日 月 周）的合法最小间隔，`CronSchedule::parse`
/// 会补齐年段。冒烟需要在几十秒的窗口里观察到足够多的 occurrence。
const TICK_EXPRESSION: &str = "* * * * * *";

static CRON_TICKS: AtomicU64 = AtomicU64::new(0);

pub(super) fn ticks() -> u64 {
    CRON_TICKS.load(Ordering::Relaxed)
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct ScheduleIdResponse {
    id: String,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct CronCancelResponse {
    cancel: String,
}

#[task(output = (), max_input = 64, max_result = 64)]
pub(super) struct CronTick;

impl NormalTask for CronTick {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        CRON_TICKS.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[utoipa::path(post, path = "/cron/tick", tag = "cron", responses((status = 200, body = ScheduleIdResponse)))]
pub(super) async fn create_tick_schedule(
    _operator: Operator,
    ctx: AppCtx,
) -> Result<Json<ScheduleIdResponse>, AppErr> {
    let schedule = CronSchedule::parse(TICK_EXPRESSION)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let handle = ctx
        .schedule_cron(CronTick, schedule, TaskOptions::default())
        .await?;
    Ok(Json(ScheduleIdResponse {
        id: handle.id().to_string(),
    }))
}

#[utoipa::path(
    delete, path = "/cron/{id}", tag = "cron",
    params(("id" = String, Path, description = "Schedule id returned by POST /cron/tick")),
    responses((status = 200, body = CronCancelResponse), (status = 400, description = "Malformed schedule id")),
)]
pub(super) async fn cancel_schedule(
    _operator: Operator,
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CronCancelResponse>, AppErr> {
    let service = ctx.require_state::<TaskService>()?;
    let Ok(id) = CronScheduleId::from_str(&id) else {
        return Err(AppErr::new(StatusCode::BAD_REQUEST, "invalid schedule id"));
    };
    let handle = service.lookup_schedule::<CronTick>(id).await?;
    let outcome = handle.cancel().await?;
    let cancel = match outcome {
        CronCancelOutcome::Cancelled => "cancelled".to_owned(),
        CronCancelOutcome::AlreadyCancelled => "already_cancelled".to_owned(),
        CronCancelOutcome::Superseded => "superseded".to_owned(),
    };
    Ok(Json(CronCancelResponse { cancel }))
}
