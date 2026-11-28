use super::{admission, claim, declaration, Store};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_core::TraceContext;
use kxed_runtime::task::storage::{
    ForeignFormatRecord, NameCount, StatusCount, StoredTaskType, TaskAdmission, TaskClaim,
};
use kxed_runtime::task::TaskStatus;
use std::time::Duration;

const SKEW_MS: i64 = 600_000;

/// 提交时的 trace 上下文随记录落库，另一条连接读回与领取时原样带出；没有上下文的记录读回 `None`。
pub async fn the_trace_context_survives_admission_and_claim(store: Store, other: Store) {
    let traced = TaskAdmission {
        trace: Some(TraceContext {
            trace_id: [7; 16],
            span_id: [9; 8],
            flags: 1,
        }),
        ..admission()
    };
    let plain = admission();
    store.admit(traced.clone()).await.unwrap();
    store.admit(plain.clone()).await.unwrap();
    let read = other.get(traced.id).await.unwrap().unwrap();
    assert_eq!(read.admission.trace, traced.trace);
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 2);
    for task in claimed {
        let expected = if task.admission.id == traced.id {
            traced.trace
        } else {
            plain.trace
        };
        assert_eq!(task.admission.trace, expected);
    }
}

/// 普查按 (key, name, version) 只数未结束的记录；已取消的终态记录不计入。
pub async fn name_census_counts_unfinished_records_per_declaration(store: Store, other: Store) {
    let renamed = StoredTaskType {
        kind: 401,
        name: "store_contract::Renamed".into(),
        version: 2,
    };
    for _ in 0..2 {
        store.admit(admission()).await.unwrap();
    }
    store
        .admit(TaskAdmission {
            task_type: renamed.clone(),
            ..admission()
        })
        .await
        .unwrap();
    let cancelled = admission();
    store.admit(cancelled.clone()).await.unwrap();
    let retention = Duration::from_secs(60);
    store
        .cancel(
            cancelled.id,
            Bytes::from_static(b"x"),
            retention,
            Actor::system(),
        )
        .await
        .unwrap();
    let mut counts = other.name_census().await.unwrap();
    counts.sort_by_key(|count| count.key);
    let expected = [(declaration(), 2), (renamed, 1)].map(|(declared, pending)| NameCount {
        key: declared.kind,
        name: declared.name,
        version: declared.version,
        pending,
    });
    assert_eq!(counts, expected);
}

/// 按状态的普查把延迟提交、立即提交与已领取的记录分开计数；终态记录不计入，另一条连接读到同一结论。
pub async fn status_census_counts_unfinished_records_per_status(store: Store, other: Store) {
    let now = store.clock_unix_ms().await.unwrap();
    let mut delayed = admission();
    delayed.due_unix_ms = now + SKEW_MS;
    delayed.scheduled = true;
    store.admit(delayed).await.unwrap();
    for _ in 0..2 {
        store.admit(admission()).await.unwrap();
    }
    let cancelled = admission();
    store.admit(cancelled.clone()).await.unwrap();
    store
        .cancel(
            cancelled.id,
            Bytes::from_static(b"x"),
            Duration::from_secs(60),
            Actor::system(),
        )
        .await
        .unwrap();
    let claimed = other
        .claim(TaskClaim {
            limit: 1,
            ..claim(1)
        })
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);

    let order = [
        TaskStatus::Scheduled,
        TaskStatus::Queued,
        TaskStatus::Running,
    ];
    let rank = |status: TaskStatus| order.iter().position(|candidate| *candidate == status);
    let mut counts = other.status_census().await.unwrap();
    counts.sort_by_key(|count| rank(count.status));
    let expected = order.map(|status| StatusCount {
        key: declaration().kind,
        name: declaration().name,
        version: declaration().version,
        status,
        records: 1,
        due: 0,
    });
    assert_eq!(counts, expected);
}

/// 到期的排期记录计入 `due`，未到期的只计入 `scheduled`：`drain_tasks` 靠这一项区分「已经该跑」与「还没到期」。
pub async fn status_census_counts_due_scheduled_records(store: Store, other: Store) {
    let now = store.clock_unix_ms().await.unwrap();
    let mut waiting = admission();
    waiting.due_unix_ms = now + SKEW_MS;
    waiting.scheduled = true;
    let mut ready = admission();
    ready.due_unix_ms = now;
    ready.scheduled = true;
    for task in [waiting, ready] {
        store.admit(task).await.unwrap();
    }
    let counts = other.status_census().await.unwrap();
    assert_eq!(counts.len(), 1, "{counts:?}");
    assert_eq!(
        (counts[0].status, counts[0].records, counts[0].due),
        (TaskStatus::Scheduled, 2, 1),
        "{counts:?}"
    );
}

/// 运维列出读不懂信封格式的记录：只看未结束记录输入的首字节，读得懂的格式与终态记录都不列出。
pub async fn foreign_format_records_list_unfinished_records_by_first_byte(
    store: Store,
    other: Store,
) {
    let with = |input: &'static [u8]| TaskAdmission {
        input: Bytes::from_static(input),
        ..admission()
    };
    let (readable, foreign, cancelled) = (with(&[5, 1]), with(&[9, 1]), with(&[7, 1]));
    for record in [&readable, &foreign, &cancelled] {
        store.admit(record.clone()).await.unwrap();
    }
    let result = Bytes::from_static(b"x");
    let retention = Duration::from_secs(60);
    let cancel = store.cancel(cancelled.id, result, retention, Actor::system());
    assert_eq!(cancel.await.unwrap(), Some(TaskStatus::Cancelled));
    let listed = other.foreign_format_records(&[4, 5], 16).await.unwrap();
    let expected = ForeignFormatRecord {
        id: foreign.id,
        task_type: declaration(),
        status: TaskStatus::Queued,
        format: 9,
    };
    assert_eq!(listed, [expected]);
    let none = other.foreign_format_records(&[4, 5], 0).await.unwrap();
    assert!(none.is_empty());
}

/// 以 due 相对存储时钟的偏移模拟两台机器的时钟差：接纳方本机时钟领先时，立即任务在唤醒的那次领取中就可领取。
pub async fn immediate_admission_is_claimable_under_a_lagging_store_clock(
    store: Store,
    other: Store,
) {
    let now = store.clock_unix_ms().await.unwrap();
    let mut scheduled = admission();
    scheduled.due_unix_ms = now + SKEW_MS;
    scheduled.scheduled = true;
    store.admit(scheduled.clone()).await.unwrap();
    let mut immediate = admission();
    immediate.due_unix_ms = now + SKEW_MS;
    store.admit(immediate.clone()).await.unwrap();
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, immediate.id);
    let later = other.clock_unix_ms().await.unwrap();
    assert!(claimed[0].admission.due_unix_ms <= later);
    let kept = other.get(scheduled.id).await.unwrap().unwrap();
    assert_eq!(kept.status, TaskStatus::Scheduled);
    assert_eq!(kept.admission.due_unix_ms, now + SKEW_MS);
}

/// 存储时钟领先时保留本机 due，执行端按本机时钟换算不会把立即任务当成未来任务。
pub async fn immediate_admission_keeps_its_due_under_a_leading_store_clock(
    store: Store,
    other: Store,
) {
    let now = store.clock_unix_ms().await.unwrap();
    let mut immediate = admission();
    immediate.due_unix_ms = now - SKEW_MS;
    store.admit(immediate.clone()).await.unwrap();
    let stored = other.get(immediate.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Queued);
    assert_eq!(stored.admission.due_unix_ms, now - SKEW_MS);
    let claimed = other.claim(claim(2)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.due_unix_ms, now - SKEW_MS);
}
