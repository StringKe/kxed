use super::{DatabaseFixture, FaultStore, Host, Probe, TaskOutcome};
use crate::service_support::{settings, settled};
use crate::support::wake_driven;
use std::sync::atomic::Ordering;

/// 提示触发的领取只因持锁跳过而空手而归时，提示已被消费：dispatcher 必须按存储退避重领，不能等 idle poll。
/// SQLite 不会报告持锁跳过，由 FaultStore 交还领到的记录并报告 `contended` 来构造，默认门禁因此覆盖这条路径。
#[tokio::test]
async fn a_claim_skipped_behind_a_lock_is_retried_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.contend_next_claim.store(true, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, wake_driven(settings())).await;
    let task = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    let Ok(outcome) = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task)).await
    else {
        panic!(
            "被锁跳过的任务必须在退避后重领，不能等待 idle poll，status: {:?}",
            task.status().await
        );
    };
    let outcome = outcome.unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    assert!(!store.contend_next_claim.load(Ordering::Acquire));
    host.service.shutdown().await.unwrap();
}

/// 多轮领取的后续轮失败时，已领到的任务照常执行，被吞掉的失败仍计入 claim 存储错误。
#[tokio::test]
async fn a_partial_claim_cut_short_by_a_later_round_still_counts_a_claim_error() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.interrupt_claims.store(true, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, settings()).await;
    let task = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .expect("部分领取到的任务必须照常执行")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert!(!store.interrupt_claims.load(Ordering::Acquire));
    let metrics = host.service.render_metrics();
    assert!(
        metrics.contains("kxed_task_storage_errors_total{operation=\"claim\"} 1\n"),
        "{metrics}"
    );
    host.service.shutdown().await.unwrap();
}
