//! 格式 5 执行信封记录照常领取执行，不进入 `task list --foreign-format`。

use super::service_support::{Host, Probe, settled};
use super::support::DatabaseFixture;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_runtime::task::storage::{TaskAdmission, TaskStore};
use kxed_runtime::task::{CancelOutcome, TaskId, TaskOutcome};
use std::sync::Arc;

/// 格式 5 与格式 6 的无退避表执行信封仅差首字节；将延迟记录的输入首字节置为 5 并作为立即到期记录接纳。
#[tokio::test]
async fn a_format_5_execution_envelope_runs() {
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
    assert!(
        host.service
            .foreign_format_records(16)
            .await
            .unwrap()
            .is_empty()
    );
    let handle = host.service.lookup_task::<Probe>(id).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the format 5 record runs")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    host.service.shutdown().await.unwrap();
}
