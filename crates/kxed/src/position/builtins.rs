//! 内置 `task.status` 与 `task.cancel`：先验签并核对调用方，再按签名串里的 procedure 选中登记的 Task 类型回查。

use super::{registered, status_name};
use kxed_core::garde;
use kxed_core::utoipa::{self, ToSchema};
use kxed_core::{AppCtx, AppErr, CallFailure};
use kxed_runtime::procedure::{mutation, query, verify_task_ref};
use kxed_runtime::task::TaskStatus;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskRefInput {
    /// task 位置的 procedure 返回的签名串；长度与格式由验签判定。
    pub task: String,
}

impl garde::Validate for TaskRefInput {
    type Context = ();

    fn validate_into(&self, _: &(), _: &mut dyn FnMut() -> garde::Path, _: &mut garde::Report) {}
}

/// 任务的当前状态；成功时带结果，失败时带错误的状态码与 code。
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct TaskView {
    pub status: String,
    #[schema(value_type = Option<Object>)]
    pub output: Option<serde_json::Value>,
    pub error: Option<TaskViewFailure>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct TaskViewFailure {
    pub status: u16,
    pub code: String,
}

impl TaskView {
    pub(super) fn new(status: TaskStatus) -> Self {
        Self {
            status: status_name(status),
            output: None,
            error: None,
        }
    }
}

impl TaskViewFailure {
    pub(super) fn of(error: &AppErr) -> Self {
        Self {
            status: error.status().as_u16(),
            code: error
                .code()
                .map_or_else(|| CallFailure::code(error).to_owned(), ToOwned::to_owned),
        }
    }
}

/// 别的用户的任务、伪造或过期的签名串与不存在的任务都是同一个 404。
#[query(name = "task.status")]
pub async fn task_status(ctx: &AppCtx, input: TaskRefInput) -> Result<TaskView, AppErr> {
    let who = ctx.require_identity().await?;
    let (id, procedure) = verify_task_ref(ctx, &who, &input.task)?;
    let entry = registered(&procedure).ok_or_else(AppErr::not_found)?;
    (entry.status)(ctx.clone(), id).await
}

/// 已结束的任务不变，返回取消后的状态。
#[mutation(name = "task.cancel")]
pub async fn task_cancel(ctx: &AppCtx, input: TaskRefInput) -> Result<TaskView, AppErr> {
    let who = ctx.require_identity().await?;
    let (id, procedure) = verify_task_ref(ctx, &who, &input.task)?;
    let entry = registered(&procedure).ok_or_else(AppErr::not_found)?;
    (entry.cancel)(ctx.clone(), id).await
}

#[inline(never)]
pub(crate) fn ensure_linked() {
    std::hint::black_box((
        <task_status as kxed_runtime::procedure::Procedure>::descriptor(),
        <task_cancel as kxed_runtime::procedure::Procedure>::descriptor(),
    ));
}
