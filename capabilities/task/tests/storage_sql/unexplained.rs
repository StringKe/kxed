use super::service_support::{settings, Host, Probe};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{StoredTaskType, TaskAdmission, TaskStore, ENVELOPE_FORMAT};
use kxed_task::{CancelOutcome, TaskFailure, TaskId, TaskOutcome, TaskSpec, TaskStatus};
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

fn input(format: u8) -> Bytes {
    Bytes::from([&[format][..], b"not-an-envelope"].concat())
}

async fn admit(fixture: &DatabaseFixture, format: u8) -> TaskId {
    let input = input(format);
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
            due_unix_ms: 0,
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

async fn until(condition: impl AsyncFn() -> bool, what: &str) {
    let wait = async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, wait)
        .await
        .expect(what);
}

const FOREIGN: &str = "kxed_task_unexplained_records_total{outcome=\"foreign_format\"}";

/// 本格式而信封解不开的记录：前四次领取保留租约到期，第五次结算为失败并进入保留期回收。
/// 读不懂格式的记录（更新的 binary，或比本版本读得懂的最旧格式更旧的 binary 写入）在同样多的租期里不执行、不计次、不结算，
/// 可以列出并取消；取消后保持 `Cancelled`，之后的领取轮次不再碰它。
#[tokio::test]
async fn an_unreadable_record_is_settled_as_failed_and_a_foreign_format_is_left_alone() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    // 结算写入超过 control_timeout 时结局未知、不计 settled；共享库上并发轮次的写入可能超过 200ms。
    config.storage_lease_duration = Duration::from_millis(1_500);
    config.control_timeout = Some(Duration::from_millis(500));
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    let (newer_format, oldest_format) = (ENVELOPE_FORMAT + 1, ENVELOPE_FORMAT - 3);
    let newer = admit(&fixture, newer_format).await;
    let oldest = admit(&fixture, oldest_format).await;
    let id = admit(&fixture, ENVELOPE_FORMAT).await;
    let store = &fixture.store;
    let status = move |id| async move { store.get(id).await.unwrap().unwrap().status };
    until(
        async || status(id).await == TaskStatus::Failed,
        "the unreadable record must settle after the claim limit",
    )
    .await;
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Unreadable)
    );
    // 计数在结算提交之后才加，读到 Failed 时可能还没加上。
    let settled = "kxed_task_unexplained_records_total{outcome=\"settled\"}";
    let metric = |series| counter(&host.service.render_metrics(), series);
    until(
        async || metric(settled) > 0,
        "the settlement must be counted",
    )
    .await;
    for (foreign, format) in [(newer, newer_format), (oldest, oldest_format)] {
        let record = fixture.store.get(foreign).await.unwrap().unwrap();
        assert!(
            !record.status.is_terminal(),
            "a foreign format must not settle"
        );
        // attempt 与检查点都在信封里：输入原样未动，说明没有开始执行、attempt 仍为 0。
        assert_eq!(record.admission.input, input(format));
    }
    // held 的四次全来自本格式那一条：异格式记录不调用 hold_unexplained。
    let held = "kxed_task_unexplained_records_total{outcome=\"held\"}";
    assert_eq!(metric(held), 4);
    assert_eq!(metric(settled), 1);
    assert!(metric(FOREIGN) >= 2);
    let listed = host.service.foreign_format_records(16).await.unwrap();
    let mut formats: Vec<(TaskId, u8)> = listed
        .iter()
        .map(|record| (record.id, record.format))
        .collect();
    formats.sort_by_key(|(_, format)| *format);
    assert_eq!(formats, [(oldest, oldest_format), (newer, newer_format)]);
    assert!(listed
        .iter()
        .all(|record| record.task_type.name == Probe::NAME));
    let outcome = host.service.cancel_any(oldest).await.unwrap();
    assert_eq!(outcome, CancelOutcome::Cancelled);
    // 仍未取消的那一条再被领取两次，说明之后的领取轮次已经跑过；取消的那一条在这期间保持原样。
    let seen = metric(FOREIGN);
    until(
        async || metric(FOREIGN) >= seen + 2,
        "the remaining foreign record must keep being claimed",
    )
    .await;
    let cancelled = fixture.store.get(oldest).await.unwrap().unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert_eq!(cancelled.admission.input, input(oldest_format));
    let listed = host.service.foreign_format_records(16).await.unwrap();
    assert_eq!(
        listed.iter().map(|record| record.id).collect::<Vec<_>>(),
        [newer]
    );
    assert_eq!(metric(held), 4);
    host.service.shutdown().await.unwrap();
}
