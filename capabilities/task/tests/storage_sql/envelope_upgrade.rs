//! 退避表加入之前的 binary 写下的执行信封格式 5：升级后照常领取执行，不进 `task list --foreign-format`。

use super::service_support::{settled, Host, Probe};
use super::support::DatabaseFixture;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_task::storage::{TaskAdmission, TaskStore};
use kxed_task::{CancelOutcome, TaskId, TaskOutcome};
use std::sync::Arc;

/// 格式 5 与格式 6 的字段与次序相同，没有退避表的重试策略写出的字节也相同，只差首字节；
/// 延迟记录的输入换上首字节 5、另起一条立即到期的记录，就是升级前写下的记录。
#[tokio::test]
async fn a_format_5_record_written_before_the_upgrade_runs() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let later = host
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .after(UNTESTED_LEASE)
        .await
        .unwrap();
    let stored = fixture.store.get(later.id()).await.unwrap().unwrap();
    assert_eq!(stored.admission.input[0], 6);
    let cancelled = host.service.cancel_any(later.id()).await.unwrap();
    assert_eq!(cancelled, CancelOutcome::Cancelled);
    let mut input = stored.admission.input.to_vec();
    input[0] = 5;
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    fixture
        .store
        .admit(TaskAdmission {
            id,
            input: input.into(),
            due_unix_ms: 0,
            scheduled: false,
            ..stored.admission
        })
        .await
        .unwrap();
    assert!(host
        .service
        .foreign_format_records(16)
        .await
        .unwrap()
        .is_empty());
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the format 5 record runs")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    host.service.shutdown().await.unwrap();
}
