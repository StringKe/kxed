use super::service_support::{settings, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{StoredTaskType, TaskAdmission, TaskStore, ENVELOPE_FORMAT};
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

async fn admit(fixture: &DatabaseFixture, format: u8) -> TaskId {
    let input = Bytes::from([&[format][..], b"not-an-envelope"].concat());
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    fixture
        .store
        .admit(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: Probe::KEY,
                name: Probe::NAME.to_owned(),
                version: Probe::VERSION,
            },
            fingerprint: *blake3::hash(&input).as_bytes(),
            input,
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            actor: Actor::system(),
            priority: kxed_task::TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        })
        .await
        .unwrap();
    id
}

/// 本格式而信封解不开的记录：前四次领取保留租约到期，第五次结算为失败并进入保留期回收。
/// 另一信封格式的记录（更新或更旧的 binary 写入）在同样多的租期里不计次、不结算，留给读得懂它的版本。
#[tokio::test]
async fn an_unreadable_record_is_settled_as_failed_and_a_foreign_format_is_left_alone() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    // 结算写入超过 control_deadline 时结局未知、不计 settled；共享库上并发轮次的写入可能超过 200ms。
    config.storage_lease_duration = Duration::from_millis(1_500);
    config.control_deadline = Some(Duration::from_millis(500));
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let newer = admit(&fixture, ENVELOPE_FORMAT + 1).await;
    let older = admit(&fixture, ENVELOPE_FORMAT - 1).await;
    let id = admit(&fixture, ENVELOPE_FORMAT).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fixture.store.get(id).await.unwrap().unwrap().status != TaskStatus::Failed {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the unreadable record must settle after the claim limit");
    let handle = host.service.lookup::<Probe>(id).await.unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Unreadable)
    );
    // 计数在结算提交之后才加，读到 Failed 时可能还没加上。
    let settled = "kxed_task_unexplained_total{outcome=\"settled\"}";
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while counter(&host.service.render_metrics(), settled) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the settlement must be counted");
    for foreign in [newer, older] {
        let status = fixture.store.get(foreign).await.unwrap().unwrap().status;
        assert_ne!(
            status,
            TaskStatus::Failed,
            "a foreign envelope format must not settle"
        );
    }
    let metrics = host.service.render_metrics();
    assert_eq!(
        counter(&metrics, "kxed_task_unexplained_total{outcome=\"held\"}"),
        4
    );
    assert_eq!(counter(&metrics, settled), 1);
    let foreign = "kxed_task_unexplained_total{outcome=\"foreign_format\"}";
    assert!(counter(&metrics, foreign) >= 2, "{metrics}");
    host.service.shutdown().await.unwrap();
}
