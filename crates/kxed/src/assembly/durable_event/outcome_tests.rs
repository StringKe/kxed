//! durable 订阅者的 `Err` 按 `CallFailure` 分类决定重试还是直接进死信，没有记录分类的 `AppErr` 5xx 重试；
//! 执行时不在每进程订阅的 Task 接纳闸门里。

use super::task::{deliver, DurableDeliveryError, DurableEventDelivery};
use crate::{event, on, AppCtx, AppErr, CallFailure};
use axum::http::StatusCode;
use kxed_event::Event;
use kxed_task::TaskSpec;

#[event]
struct DurableOutcome {
    status: u16,
}

#[on(DurableOutcome, durable)]
async fn answer(event: DurableOutcome) -> Result<(), AppErr> {
    if kxed_core::execution_origin() == kxed_core::ExecutionOrigin::EventHandler {
        return Err(AppErr::new(StatusCode::CONFLICT, "gated"));
    }
    match StatusCode::from_u16(event.status).expect("status") {
        StatusCode::OK => Ok(()),
        status => Err(AppErr::new(status, "probe")),
    }
}

async fn deliver_status(status: u16) -> Result<(), DurableDeliveryError> {
    let record = DurableEventDelivery {
        event: DurableOutcome::NAME.to_owned(),
        handler: "answer".to_owned(),
        payload: kxed_event::payload_bytes(&DurableOutcome { status }).expect("encode"),
    };
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    deliver(record, app, None).await
}

fn retried(error: &DurableDeliveryError) -> bool {
    error
        .class()
        .can_retry(DurableEventDelivery::RETRY.is_idempotent())
}

#[tokio::test]
async fn a_settled_error_is_final_and_the_others_retry() {
    deliver_status(200)
        .await
        .expect("durable subscribers run outside the per-process Task gate");

    let settled = deliver_status(422)
        .await
        .expect_err("422 is a settled business error");
    assert_eq!(settled, DurableDeliveryError::Settled("probe".to_owned()));
    assert!(!retried(&settled));

    // 没有记录分类的 5xx 按状态码推出分类：503 确定没执行，其余结果未知，durable 投递都会重试。
    for status in [500, 503, 504] {
        let error = deliver_status(status)
            .await
            .expect_err("unclassified 5xx is retried");
        assert_eq!(error, DurableDeliveryError::Failed("probe".to_owned()));
        assert!(retried(&error));
    }
}
