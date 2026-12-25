//! durable 订阅者的 `Err` 按 `CallFailure` 分类决定重试还是直接进死信，没有记录分类的 `AppErr` 5xx 重试；
//! 执行时不在每进程订阅的 Task 接纳闸门里。

use super::keyed::runtime;
use crate::{App, AppCtx, AppErr, CallFailure, event, on};
use kxed_core::http::StatusCode;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::event::Event;
use kxed_runtime::event::durable::testing_support::{
    DurableDeliveryError, DurableEventDelivery, FIELD_BYTES, clipped, deliver,
};
use kxed_runtime::task::{
    AppCtxTasks as _, DeadLetterQuery, RetryPolicy, TaskFailure, TaskOutcome, TaskService, TaskSpec,
};
use std::time::Duration;

#[event]
struct DurableOutcome {
    status: u16,
}

#[event]
struct LongFailure {
    bytes: usize,
}

/// 模拟 SMTP 瞬时故障：长错误文本仍要按策略重试。
#[on(LongFailure, durable)]
async fn long_failure(event: LongFailure) -> Result<(), AppErr> {
    Err(AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "4".repeat(event.bytes),
    ))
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
        payload: kxed_runtime::event::payload_bytes(&DurableOutcome { status }).expect("encode"),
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
    assert_eq!(
        settled,
        DurableDeliveryError::Settled {
            handler: "answer".to_owned(),
            event: DurableOutcome::NAME.to_owned(),
            message: "probe".to_owned(),
        }
    );
    assert!(!retried(&settled));

    // 没有记录分类的 5xx 按状态码推出分类：503 确定没执行，其余结果未知，durable 投递都会重试。
    for status in [500, 503, 504] {
        let error = deliver_status(status)
            .await
            .expect_err("unclassified 5xx is retried");
        assert_eq!(
            error,
            DurableDeliveryError::Failed {
                handler: "answer".to_owned(),
                event: DurableOutcome::NAME.to_owned(),
                message: "probe".to_owned(),
            }
        );
        assert!(retried(&error));
    }
}

/// 长于字段上限的失败文本截到上限，多字节字符不被切开，分类不变。
#[tokio::test]
async fn a_failure_longer_than_the_field_limit_is_clipped() {
    let record = DurableEventDelivery {
        event: LongFailure::NAME.to_owned(),
        handler: "long_failure".to_owned(),
        payload: kxed_runtime::event::payload_bytes(&LongFailure { bytes: 5000 }).expect("encode"),
    };
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let error = deliver(record, app, None)
        .await
        .expect_err("the subscriber fails");
    let DurableDeliveryError::Failed { message, .. } = &error else {
        panic!("a 503 failure stays retryable: {error:?}");
    };
    assert_eq!(message.len(), FIELD_BYTES);
    assert!(retried(&error));

    let wide = clipped("中".repeat(FIELD_BYTES));
    assert_eq!(wide.len(), FIELD_BYTES / 3 * 3);
    assert!(wide.chars().all(|character| character == '中'));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_failure_retries_by_policy_and_the_dead_letter_names_it() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let record = DurableEventDelivery {
        event: LongFailure::NAME.to_owned(),
        handler: "long_failure".to_owned(),
        payload: kxed_runtime::event::payload_bytes(&LongFailure { bytes: 200 }).expect("encode"),
    };
    let handle = app
        .submit(record)
        .key("long-failure")
        .retry(RetryPolicy::exponential(3, Duration::from_millis(1)).idempotent())
        .await
        .expect("admit the delivery");
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .expect("the delivery settles")
        .expect("result");
    let TaskOutcome::Failed(TaskFailure::RetryExhausted { attempts, last }) = &*outcome else {
        panic!("a long transient failure is retried, not dead on the first attempt: {outcome:?}");
    };
    assert_eq!(*attempts, 3);
    let DurableDeliveryError::Failed { message, .. } = last else {
        panic!("the last failure keeps its class: {last:?}");
    };
    assert_eq!(message.len(), 200);

    let service = app.state::<TaskService>().expect("task service");
    let page = service
        .dead_letters(DeadLetterQuery::default())
        .await
        .expect("dead letters");
    let letter = page
        .letters
        .iter()
        .find(|letter| letter.id == handle.id())
        .expect("the exhausted delivery is a dead letter");
    let failure = letter
        .failure
        .as_ref()
        .expect("the dead letter keeps its failure");
    assert_eq!(failure.code, "event_durable_failed");
    assert!(
        failure.message.contains("long_failure") && failure.message.contains(LongFailure::NAME),
        "{}",
        failure.message
    );
    running.shutdown().await.expect("shutdown");
}
