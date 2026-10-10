//! Cron 控制面的 HTTP 表面。schedule id 由内容派生，因此同一份计划在任意进程上
//! 创建都得到同一个 id；取消也可以由非创建者发起。

use crate::access::Operator;
use kxed::prelude::*;
use kxed::task::{CronCancelOutcome, CronScheduleId};

/// 每秒一次是 6 段表达式（秒 分 时 日 月 周）的合法最小间隔，解析时补齐年段。
/// 冒烟需要在几十秒的窗口里观察到足够多的 occurrence。
const TICK_EXPRESSION: &str = "* * * * * *";

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct ScheduleIdResponse {
    #[schema(value_type = String)]
    id: CronScheduleId,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct CronCancelResponse {
    cancel: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct CronTick;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for CronTick {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        kxed::metrics::counter!("full_backend_cron_ticks_total").increment(1);
        Ok(())
    }
}

#[utoipa::path(post, path = "/cron/tick", tag = "cron", responses((status = 200, body = ScheduleIdResponse)))]
pub(super) async fn create_tick_schedule(
    _operator: Operator,
    ctx: AppCtx,
) -> Result<Json<ScheduleIdResponse>, AppErr> {
    let handle = ctx.schedule_cron(TICK_EXPRESSION, CronTick).await?;
    Ok(Json(ScheduleIdResponse { id: handle.id() }))
}

#[utoipa::path(
    delete, path = "/cron/{id}", tag = "cron",
    params(("id" = String, Path, description = "Schedule id returned by POST /cron/tick")),
    responses((status = 200, body = CronCancelResponse), (status = 400, description = "Malformed schedule id")),
)]
pub(super) async fn cancel_schedule(
    _operator: Operator,
    Path(id): Path<CronScheduleId>,
    ctx: AppCtx,
) -> Result<Json<CronCancelResponse>, AppErr> {
    let handle = ctx.lookup_schedule::<CronTick>(id).await?;
    let outcome = handle.cancel().await?;
    let cancel = match outcome {
        CronCancelOutcome::Cancelled => "cancelled".to_owned(),
        CronCancelOutcome::AlreadyCancelled => "already_cancelled".to_owned(),
        CronCancelOutcome::Superseded => "superseded".to_owned(),
    };
    Ok(Json(CronCancelResponse { cancel }))
}
