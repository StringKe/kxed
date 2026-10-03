use super::service_support::{settings, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{StoredTaskType, TaskAdmission, TaskStore};
use kxed_task::{TaskFailure, TaskId, TaskOutcome, TaskSpec, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

fn counter(metrics: &str, series: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("missing {series}: {metrics}"))
        .parse()
        .unwrap()
}

/// 声明匹配而信封解不开的记录：前四次领取保留租约到期，第五次结算为失败并进入保留期回收。
#[tokio::test]
async fn an_unreadable_record_is_settled_as_failed_after_repeated_claims() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.storage_lease_duration = Duration::from_millis(600);
    config.control_deadline = Duration::from_millis(200);
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let input = Bytes::from_static(b"\x07not-an-envelope");
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    fixture
        .store
        .admit(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: Probe::KIND,
                identity: Probe::IDENTITY.to_owned(),
                version: Probe::VERSION,
            },
            fingerprint: *blake3::hash(&input).as_bytes(),
            input,
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            actor: Actor::system(),
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while fixture.store.get(id).await.unwrap().unwrap().status != TaskStatus::Failed {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the unreadable record must settle after the claim limit");
    let handle = host.service.lookup::<Probe>(id).await.unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Unreadable)
    );
    let metrics = host.service.render_metrics();
    assert_eq!(
        counter(&metrics, "kxed_task_unexplained_total{outcome=\"held\"}"),
        4
    );
    assert_eq!(
        counter(&metrics, "kxed_task_unexplained_total{outcome=\"settled\"}"),
        1
    );
    host.service.shutdown().await.unwrap();
}
