//! Cron 控制面的 HTTP 表面。schedule id 由内容派生，因此同一份计划在任意进程上
//! 创建都得到同一个 id；取消也可以由非创建者发起。

use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::{
    CronCancelOutcome, CronControlError, CronLookupError, CronScheduleError, CronScheduleId,
};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

/// 每秒一次是 6 段表达式（秒 分 时 日 月 周）的合法最小间隔，`CronSchedule::parse`
/// 会补齐年段。冒烟需要在几十秒的窗口里观察到足够多的 occurrence。
const TICK_EXPRESSION: &str = "* * * * * *";
const RESULT_BYTES: usize = 64;

static CRON_TICKS: AtomicU64 = AtomicU64::new(0);

pub(super) fn ticks() -> u64 {
    CRON_TICKS.load(Ordering::Relaxed)
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct ScheduleIdResponse {
    id: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(super) struct CronCancelResponse {
    cancel: String,
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 6107
)]
pub(super) struct CronTick;

impl NormalTask for CronTick {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            CRON_TICKS.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
    }
}

pub(super) async fn create_tick_schedule(ctx: AppCtx) -> Result<Json<ScheduleIdResponse>, AppErr> {
    let service = service(&ctx)?;
    let schedule = CronSchedule::parse(TICK_EXPRESSION)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let options = TaskOptions::new(RESULT_BYTES)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let handle = CronTick
        .schedule_cron(&service, schedule, options)
        .await
        .map_err(schedule_error)?;
    Ok(Json(ScheduleIdResponse {
        id: handle.id().to_string(),
    }))
}

pub(super) async fn cancel_schedule(
    Path(id): Path<String>,
    ctx: AppCtx,
) -> Result<Json<CronCancelResponse>, AppErr> {
    let service = service(&ctx)?;
    let Ok(id) = CronScheduleId::from_str(&id) else {
        return Err(AppErr::new(StatusCode::BAD_REQUEST, "invalid schedule id"));
    };
    let handle = service
        .lookup_schedule::<CronTick>(id)
        .await
        .map_err(lookup_error)?;
    let outcome = handle.cancel().await.map_err(control_error)?;
    let cancel = match outcome {
        CronCancelOutcome::Cancelled => "cancelled".to_owned(),
        CronCancelOutcome::AlreadyCancelled => "already_cancelled".to_owned(),
    };
    Ok(Json(CronCancelResponse { cancel }))
}

fn service(ctx: &AppCtx) -> Result<std::sync::Arc<TaskService>, AppErr> {
    ctx.state::<TaskService>()
        .ok_or_else(|| AppErr::message("TaskService unavailable"))
}

fn lookup_error(error: CronLookupError) -> AppErr {
    match error {
        CronLookupError::Storage(error) => super::tasks_api::storage_error(error),
        CronLookupError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "schedule not found"),
        CronLookupError::TypeMismatch { .. } | CronLookupError::SchemaMismatch => {
            AppErr::new(StatusCode::CONFLICT, "schedule declaration mismatch")
        }
    }
}

/// 跨进程取消没有拿到全部成员的确认时返回 503：此时旧计划可能还在别的进程上，
/// 报成功等于让调用方相信一条仍会触发的计划已经消失。
fn control_error(error: CronControlError) -> AppErr {
    match error {
        CronControlError::Storage(error) => super::tasks_api::storage_error(error),
        CronControlError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "cron owner unavailable")
        }
        CronControlError::Closed => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "cron control closed")
        }
    }
}

fn schedule_error(error: CronScheduleError) -> AppErr {
    match error {
        CronScheduleError::Storage(error) => super::tasks_api::storage_error(error),
        CronScheduleError::InvalidSchedule(_)
        | CronScheduleError::InvalidOptions(_)
        | CronScheduleError::TooLarge => AppErr::new(StatusCode::BAD_REQUEST, error.to_string()),
        CronScheduleError::StorageUnsupported => {
            AppErr::new(StatusCode::NOT_IMPLEMENTED, error.to_string())
        }
        CronScheduleError::Closed
        | CronScheduleError::NoExecutor
        | CronScheduleError::NoScheduler
        | CronScheduleError::AdmissionTimeout => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        CronScheduleError::ForbiddenOrigin | CronScheduleError::Serialization => {
            AppErr::message("cron schedule was rejected")
        }
    }
}
