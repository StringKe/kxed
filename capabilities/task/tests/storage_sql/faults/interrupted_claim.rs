use super::{options, DatabaseFixture, FaultStore, Host, InstanceTrigger, Probe, TaskOutcome};
use crate::service_support::{settings, settled};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 多轮领取的后续轮失败时，已领到的任务照常执行，被吞掉的失败仍计入 claim 存储错误。
#[tokio::test]
async fn a_partial_claim_cut_short_by_a_later_round_still_counts_a_claim_error() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.interrupt_claims.store(true, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, settings()).await;
    let task = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&task))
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
