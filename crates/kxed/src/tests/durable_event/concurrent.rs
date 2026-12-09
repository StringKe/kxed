//! 一次发布的各订阅者记录并发接纳：同时到达存储的写入才能合进同一批提交。

use super::two_subscribers;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::event::durable::testing_support::submit_each;
use kxed_runtime::event::EmitError;
use kxed_runtime::task::TaskSubmitError;
use std::sync::Arc;
use tokio::sync::Barrier;

/// 每条记录先等另一条也开始才返回：逐条 `.await` 的实现会在第一条上永远等下去。
#[tokio::test]
async fn deliveries_are_in_flight_together() {
    let both_started = Arc::new(Barrier::new(2));
    let admitted = submit_each(two_subscribers(), |_, _| {
        let both_started = both_started.clone();
        async move {
            both_started.wait().await;
            Ok(())
        }
    });
    tokio::time::timeout(EVENT_LIMIT, admitted)
        .await
        .expect("both records are submitted before either completes")
        .expect("every subscriber is admitted");
}

/// 前一条失败时后一条照常接纳：它的 Task 已经写入、会执行，所以要列进 `admitted`。
#[tokio::test]
async fn a_record_admitted_beside_an_earlier_failure_is_reported() {
    let mut calls = 0;
    let error = submit_each(two_subscribers(), |_, _| {
        calls += 1;
        std::future::ready(match calls {
            1 => Err(TaskSubmitError::Closed),
            _ => Ok(()),
        })
    })
    .await
    .expect_err("the first subscriber is not admitted");
    let EmitError::PartiallyAdmitted { admitted, error } = error else {
        panic!("expected PartiallyAdmitted, got {error:?}");
    };
    assert_eq!(admitted, ["mail".to_owned()]);
    assert_eq!(error, TaskSubmitError::Closed);
}
