use kxed_core::testing::{
    PluginHarness, RunningPluginHarness, EVENT_LIMIT, UNTESTED_DEADLINE, UNTESTED_LEASE,
};
use kxed_core::{AppErr, StatusCode};
use kxed_runtime::task::{
    task, AppCtxTasks, CancelOutcome, NormalTask, TaskCtx, TaskOutcome, TaskOutputError,
    TaskPlugin, TaskSettings,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

#[derive(Serialize, Deserialize)]
struct OutputCharge {
    paid: bool,
}

#[task]
impl NormalTask for OutputCharge {
    async fn run(self, _ctx: &TaskCtx) -> Result<String, AppErr> {
        if self.paid {
            return Err(AppErr::new(StatusCode::CONFLICT, "order is paid").with_code("order_paid"));
        }
        Ok("charged".to_owned())
    }
}

/// 一直运行到被框架打断，用来观察截止时刻的结局。
#[derive(Serialize, Deserialize)]
struct OutputStall;

#[task]
impl NormalTask for OutputStall {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        tokio::time::sleep(UNTESTED_LEASE).await;
        Ok(())
    }
}

async fn boot() -> RunningPluginHarness {
    PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .unwrap()
}

#[tokio::test]
async fn output_returns_the_value_and_keeps_the_business_error() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let charged = ctx.submit(OutputCharge { paid: false }).await.unwrap();
    assert_eq!(charged.output().await.unwrap(), "charged");
    assert_eq!(charged.output().await.unwrap(), "charged");
    assert!(matches!(
        charged.outcome().await.unwrap().as_ref(),
        TaskOutcome::Succeeded(value) if value == "charged"
    ));

    let paid = ctx.submit(OutputCharge { paid: true }).await.unwrap();
    let error = paid.output().await.unwrap_err();
    assert!(
        matches!(&error, TaskOutputError::Business(business) if business.code() == Some("order_paid"))
    );
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.code(), Some("order_paid"));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_cancelled_task_converts_to_409() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let handle = ctx
        .submit(OutputCharge { paid: false })
        .after(UNTESTED_DEADLINE)
        .await
        .unwrap();
    assert_eq!(handle.cancel().await.unwrap(), CancelOutcome::Cancelled);
    let error = handle.output().await.unwrap_err();
    assert_eq!(error, TaskOutputError::Cancelled);
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.code(), Some("task_cancelled"));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_elapsed_deadline_converts_to_504() {
    let mut app = boot().await;
    let ctx = app.app().clone();
    let handle = ctx
        .submit(OutputStall)
        .deadline(SystemTime::now() + Duration::from_millis(50))
        .await
        .unwrap();
    let error = tokio::time::timeout(EVENT_LIMIT, handle.output())
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error, TaskOutputError::DeadlineExceeded);
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.code(), Some("task_deadline_exceeded"));
    app.shutdown().await.unwrap();
}
