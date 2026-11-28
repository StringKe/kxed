//! procedure 的 task 与 resident 位置在 facade 一侧的接线：提交 Task、查询与取消、按 key 调 Resident。
//! 宏展开经 `kxed::__private` 调这里；core 不依赖 Task 与 Resident。

pub(crate) mod builtins;

use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::resident::{AppCtxResidents, Resident, ResidentMessage};
use kxed_runtime::task::{AppCtxTasks, TaskHandle, TaskOutputError, TaskSpec, TaskStatus};
use std::fmt::Display;

pub use builtins::{task_cancel, task_status, TaskRefInput, TaskView, TaskViewFailure};

type View = fn(AppCtx, String) -> BoxFuture<'static, Result<TaskView, AppErr>>;

/// task 位置的 procedure 登记的查询与取消入口：签名串里的 procedure 名选中它，再按该 Task 类型回查。
#[doc(hidden)]
pub struct ProcedureTask {
    pub procedure: &'static str,
    pub status: View,
    pub cancel: View,
}

inventory::collect!(ProcedureTask);

fn registered(procedure: &str) -> Option<&'static ProcedureTask> {
    inventory::iter::<ProcedureTask>().find(|entry| entry.procedure == procedure)
}

/// 请求带 `Idempotency-Key` 时同一个键命中同一个任务，返回它的任务号。
#[doc(hidden)]
pub async fn submit_procedure_task<T: TaskSpec>(
    ctx: &AppCtx,
    task: T,
    key: Option<String>,
) -> Result<String, AppErr> {
    let handle = ctx.submit(task).maybe_key(key).await?;
    Ok(handle.id().to_string())
}

#[doc(hidden)]
pub fn procedure_task_status<T>(
    ctx: AppCtx,
    id: String,
) -> BoxFuture<'static, Result<TaskView, AppErr>>
where
    T: TaskSpec<Error = AppErr>,
{
    Box::pin(async move { view(&ctx.lookup_task::<T>(&id).await?).await })
}

#[doc(hidden)]
pub fn procedure_task_cancel<T>(
    ctx: AppCtx,
    id: String,
) -> BoxFuture<'static, Result<TaskView, AppErr>>
where
    T: TaskSpec<Error = AppErr>,
{
    Box::pin(async move {
        let handle = ctx.lookup_task::<T>(&id).await?;
        handle.cancel().await?;
        view(&handle).await
    })
}

async fn view<T: TaskSpec<Error = AppErr>>(handle: &TaskHandle<T>) -> Result<TaskView, AppErr> {
    let status = handle.status().await?;
    let mut view = TaskView::new(status);
    if status != TaskStatus::Succeeded && !matches!(status, TaskStatus::Failed | TaskStatus::Dead) {
        return Ok(view);
    }
    match handle.output().await {
        Ok(output) => view.output = Some(serde_json::to_value(output).map_err(AppErr::internal)?),
        Err(TaskOutputError::Business(error)) => view.error = Some(TaskViewFailure::of(&error)),
        Err(other) => view.error = Some(TaskViewFailure::of(&AppErr::from(other))),
    }
    Ok(view)
}

/// Resident id 带租户前缀（无租户时是 guard 名），两个租户里同名的 key 不落到同一个实例。
#[doc(hidden)]
pub fn procedure_resident_id(ctx: &AppCtx, key: &impl Display) -> Result<String, AppErr> {
    let who = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    let scope = who.tenant().unwrap_or(who.guard().as_str()).to_owned();
    Ok(format!("{scope}:{key}"))
}

#[doc(hidden)]
pub async fn procedure_resident_call<R, M>(
    ctx: &AppCtx,
    id: String,
    message: M,
) -> Result<M::Reply, AppErr>
where
    R: Resident,
    R::Error: Into<AppErr>,
    M: ResidentMessage<R>,
{
    Ok(ctx.resident::<R>(id).call(message).await?)
}

/// 线上的任务状态名，与 `TaskStatus` 的 serde 名一致。
fn status_name(status: TaskStatus) -> String {
    match serde_json::to_value(status) {
        Ok(serde_json::Value::String(name)) => name,
        _ => format!("{status:?}"),
    }
}
