//! 房间对账：Task 带房间的亲和落到房间所在的进程，第一次运行写检查点后推迟，推迟后的那次运行从检查点继续。
//! 领取记录的进程与房间所在进程不同时这次执行经 Fabric 转发，检查点与推迟照样生效。

use super::GameRoom;
use kxed::plugins::openapi::utoipa;
use kxed::prelude::*;
use kxed::task::{TaskAffinity, TaskOutcome};
use std::time::Duration;

const RECHECK: Duration = Duration::from_millis(200);

#[derive(Serialize, Deserialize)]
pub(crate) struct Reconcile {
    room: String,
}

// `checkpointed_by` 是写检查点那次运行的进程号，`resumed_by` 是推迟后读回检查点的那次运行的进程号。
// 不写 rustdoc：`ToSchema` 会把它当作 schema 说明写进 OpenAPI 文档。
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct ReconcileReport {
    checkpointed_by: u32,
    resumed_by: u32,
}

#[task(max_input = 512, max_result = 64)]
impl NormalTask for Reconcile {
    async fn run(self, ctx: &TaskCtx) -> Result<ReconcileReport, AppErr> {
        let process = std::process::id();
        if let Some(checkpointed_by) = ctx.last_checkpoint::<u32>()? {
            return Ok(ReconcileReport {
                checkpointed_by,
                resumed_by: process,
            });
        }
        ctx.checkpoint(&process).await?;
        ctx.snooze_for(RECHECK)?;
        Ok(ReconcileReport {
            checkpointed_by: process,
            resumed_by: process,
        })
    }
}

#[utoipa::path(
    post, path = "/rooms/{room}/reconcile", tag = "residents", params(("room" = String, Path, description = "Room Resident id")),
    responses((status = 200, description = "Both runs of the reconcile Task, after its snooze", body = ReconcileReport), (status = 400, description = "Invalid room id"), (status = 500, description = "The reconcile Task failed")),
)]
pub(crate) async fn reconcile(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<ReconcileReport>, AppErr> {
    let affinity = TaskAffinity::new(GameRoom::NAME, room.clone())?;
    let handle = ctx.submit(Reconcile { room }).affinity(affinity).await?;
    match handle.outcome().await?.as_ref() {
        TaskOutcome::Succeeded(report) => Ok(Json(report.clone())),
        outcome => Err(AppErr::internal(format!(
            "reconcile Task ended as {outcome:?}"
        ))),
    }
}
