//! `TaskStore::unfinished_named`：只列出名字相符、尚未结束的记录，带着写入时的输入，条数受 `limit` 约束。

use super::{admission, declaration, Store, RETENTION};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{StoredTaskType, TaskAdmission};
use kxed_runtime::task::TaskStatus;

pub async fn unfinished_named_lists_unfinished_records_with_their_input(
    store: Store,
    other: Store,
) {
    let now = store.clock_unix_ms().await.unwrap();
    let with = |input: &'static [u8]| TaskAdmission {
        input: Bytes::from_static(input),
        ..admission()
    };
    let scheduled = TaskAdmission {
        scheduled: true,
        due_unix_ms: now + 3_600_000,
        ..with(b"scheduled-input")
    };
    let (queued, cancelled) = (with(b"queued-input"), with(b"cancelled-input"));
    let elsewhere = TaskAdmission {
        task_type: StoredTaskType {
            kind: 410,
            name: "store_contract_unfinished_elsewhere".into(),
            version: 1,
        },
        ..with(b"elsewhere-input")
    };
    for record in [&scheduled, &queued, &cancelled, &elsewhere] {
        store.admit(record.clone()).await.unwrap();
    }
    let result = Bytes::from_static(b"x");
    let cancel = store.cancel(cancelled.id, result, RETENTION, Actor::system());
    assert_eq!(cancel.await.unwrap(), Some(TaskStatus::Cancelled));

    let mut listed: Vec<_> = other
        .unfinished_named(declaration().name, 16)
        .await
        .unwrap()
        .into_iter()
        .map(|record| (record.admission.id, record.status, record.admission.input))
        .collect();
    listed.sort_by_key(|(id, ..)| *id);
    let mut expected = vec![
        (scheduled.id, TaskStatus::Scheduled, scheduled.input.clone()),
        (queued.id, TaskStatus::Queued, queued.input.clone()),
    ];
    expected.sort_by_key(|(id, ..)| *id);
    assert_eq!(listed, expected);

    let limited = other.unfinished_named(declaration().name, 1).await.unwrap();
    assert_eq!(limited.len(), 1);
    let absent = other.unfinished_named("store_contract_absent".into(), 16);
    assert!(absent.await.unwrap().is_empty());
}
