use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::{TaskId, TaskPriority, TaskService};
use std::sync::atomic::{AtomicBool, Ordering};

/// 模拟的支付网关：下线期间扣款以业务错误失败并进入死信，恢复后由运维重放。
pub(crate) struct Gateway {
    online: AtomicBool,
}

impl Default for Gateway {
    fn default() -> Self {
        Self {
            online: AtomicBool::new(true),
        }
    }
}

#[task(
    identity = "task-queues.charge-card",
    dead_letter,
    priority = "high",
    max_input = 256
)]
pub(crate) struct ChargeCard {
    pub(crate) order: u64,
}

impl NormalTask for ChargeCard {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let gateway = ctx.app().require_state::<Gateway>()?;
        if !gateway.online.load(Ordering::Acquire) {
            return Err(AppErr::new(
                StatusCode::BAD_GATEWAY,
                format!("payment gateway declined order {}", self.order),
            ));
        }
        Ok(())
    }
}

#[task(identity = "task-queues.export-report", queue = "reports", priority = "low", output = String, max_input = 256, max_result = 256)]
pub(crate) struct ExportReport {
    pub(crate) name: String,
}

pub(crate) const DAILY_SALES: &str = "daily-sales";
pub(crate) const MONTHLY_LEDGER: &str = "monthly-ledger";

impl ExportReport {
    pub(crate) fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }
}

/// 导出期间占用 `reports` 队列的名额，扣款所在的默认队列不受影响。
impl NormalTask for ExportReport {
    async fn run(self, _: &TaskCtx) -> Result<String, AppErr> {
        kxed::tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        Ok(format!("{}.csv", self.name))
    }
}

pub(crate) async fn charge(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let handle = ctx
        .submit(ChargeCard { order }, TaskOptions::default())
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": handle.id().to_string() })),
    ))
}

#[derive(Deserialize)]
pub(crate) struct ReportParams {
    #[serde(default)]
    urgent: bool,
}

/// `urgent=true` 只抬升这一次提交的优先级，声明上的 `low` 不变。
pub(crate) async fn export_report(
    ctx: AppCtx,
    Path(name): Path<String>,
    Query(params): Query<ReportParams>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    if name.is_empty() || name.len() > 64 {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            "report name must be 1..=64 bytes",
        ));
    }
    let options = if params.urgent {
        TaskOptions::default().with_priority(TaskPriority::High)
    } else {
        TaskOptions::default()
    };
    let handle = ctx.submit(ExportReport { name }, options).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "task_id": handle.id().to_string() })),
    ))
}

pub(crate) async fn charge_status(
    ctx: AppCtx,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppErr> {
    let id = id.parse::<TaskId>()?;
    let handle = ctx
        .require_state::<TaskService>()?
        .lookup::<ChargeCard>(id)
        .await?;
    Ok(Json(json!({ "status": handle.status().await? })))
}

pub(crate) async fn set_gateway(
    ctx: AppCtx,
    Path(state): Path<String>,
) -> Result<StatusCode, AppErr> {
    let online = match state.as_str() {
        "up" => true,
        "down" => false,
        _ => {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "gateway state is up or down",
            ))
        }
    };
    ctx.require_state::<Gateway>()?
        .online
        .store(online, Ordering::Release);
    Ok(StatusCode::NO_CONTENT)
}
