use super::{DatabaseFixture, child, child_claim, definition, root};
use kxed_runtime::task::storage::{
    GRAPH_APPEND_BATCH, GraphAppendOutcome, GraphChildBatch, GraphChildEntry, GraphStore, TaskStore,
};
use kxed_runtime::task::{TaskId, TaskMode, TaskStatus};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use std::collections::BTreeSet;
use std::time::Duration;

#[tokio::test]
async fn a_ready_graph_batch_is_claimed_within_the_default_control_timeout() {
    let fixture = DatabaseFixture::new().await;
    let mut definition = definition(TaskMode::Map);
    definition.max_children = 32;
    definition.max_bytes = 65_536;
    definition.max_in_flight = 8;
    definition.reorder_window = 32;
    for _ in 0..16 {
        let root = root(&fixture, definition.clone()).await;
        assert!(
            fixture
                .store
                .renew(root, Duration::from_secs(60))
                .await
                .unwrap()
        );
        for ordinal in 0..32 {
            fixture
                .store
                .append_graph_child(child(root, ordinal, &ordinal.to_string()))
                .await
                .unwrap();
        }
    }
    let mut request = child_claim(2);
    request.limit = 8;
    let records = tokio::time::timeout(
        kxed_runtime::task::TaskSettings::default().control_timeout(),
        fixture.store.claim(request),
    )
    .await
    .expect("ready graph claims exceeded the public control timeout")
    .unwrap();
    assert_eq!(records.len(), 8);
    let ids: std::collections::BTreeSet<_> =
        records.iter().map(|record| record.admission.id).collect();
    assert_eq!(ids.len(), 8);
    assert!(records.iter().all(|record| record.lease.is_some()));
}

#[tokio::test]
async fn a_saturated_graph_does_not_delay_claims_of_later_ready_tasks() {
    let fixture = DatabaseFixture::new().await;
    let mut definition = definition(TaskMode::Map);
    definition.max_children = 4096;
    definition.max_bytes = 4096 * 2048;
    let root = root(&fixture, definition.clone()).await;
    assert!(
        fixture
            .store
            .renew(root, Duration::from_secs(60))
            .await
            .unwrap()
    );
    for first in (0..4096).step_by(GRAPH_APPEND_BATCH) {
        let children = (first..first + GRAPH_APPEND_BATCH as u32)
            .map(|ordinal| {
                let child = child(root, ordinal, &ordinal.to_string());
                GraphChildEntry {
                    ordinal,
                    key: child.key,
                    task: child.task,
                }
            })
            .collect();
        assert_eq!(
            fixture
                .store
                .append_graph_children(GraphChildBatch { root, children })
                .await
                .unwrap(),
            GraphAppendOutcome::Inserted
        );
    }
    let mut request = child_claim(2);
    request.limit = 2;
    assert_eq!(fixture.store.claim(request.clone()).await.unwrap().len(), 2);
    let mut ready = super::super::support::admission();
    ready.due_unix_ms = 1;
    fixture.store.admit(ready.clone()).await.unwrap();
    request
        .declarations
        .push(super::super::support::declaration());
    request.limit = 1;
    let records = tokio::time::timeout(
        kxed_runtime::task::TaskSettings::default().control_timeout(),
        fixture.store.claim(request),
    )
    .await
    .expect(
        "children held back by the in-flight quota delayed a ready task past the control timeout",
    )
    .unwrap();
    assert_eq!(
        records
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        [ready.id]
    );
}

#[tokio::test]
async fn claim_limit_applies_after_graph_window_and_capacity_filters() {
    let fixture = DatabaseFixture::new().await;
    let mut definition = definition(TaskMode::Map);
    definition.max_in_flight = 1;
    definition.reorder_window = 1;
    let root = root(&fixture, definition.clone()).await;
    let mut first = child(root, 0, "first");
    first.task.id = TaskId::from_bytes([10; 16]);
    let mut second = child(root, 1, "second");
    second.task.id = TaskId::from_bytes([1; 16]);
    for task in [first.clone(), second.clone()] {
        fixture.store.append_graph_child(task).await.unwrap();
    }
    let mut request = child_claim(2);
    request.limit = 1;
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, first.task.id);
    let mut unrelated = super::super::support::admission();
    unrelated.task_type = definition.child_type;
    unrelated.id = TaskId::from_bytes([20; 16]);
    fixture.store.admit(unrelated.clone()).await.unwrap();
    let available = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(available.len(), 1);
    assert_eq!(available[0].admission.id, unrelated.id);
    fixture
        .store
        .finish(
            claimed[0].lease.unwrap(),
            TaskStatus::Succeeded,
            "result".into(),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let next = fixture.store.claim(request).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].admission.id, second.task.id);
}

/// 图记录无法解码时仅隔离该 root 的 child，其余图与独立任务照常领取；租期届满后重新尝试，记录恢复有效后恢复领取。
#[tokio::test]
async fn a_corrupt_graph_is_isolated_until_its_hold_expires() {
    let fixture = DatabaseFixture::new().await;
    let bad = root(&fixture, definition(TaskMode::Map)).await;
    let good = root(&fixture, definition(TaskMode::Map)).await;
    for lease in [bad, good] {
        assert!(
            fixture
                .store
                .renew(lease, Duration::from_secs(60))
                .await
                .unwrap()
        );
    }
    let bad_child = child(bad, 0, "bad");
    let good_child = child(good, 0, "good");
    for request in [&bad_child, &good_child] {
        fixture
            .store
            .append_graph_child(request.clone())
            .await
            .unwrap();
    }
    let mut plain = super::super::support::admission();
    plain.task_type = definition(TaskMode::Map).child_type;
    fixture.store.admit(plain.clone()).await.unwrap();
    let set_format = |format: i64| {
        Query::update()
            .table("kxed_task_graphs")
            .value("format_version", format)
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .and_where(Expr::col("root_id").eq(bad.id.to_string()))
            .to_owned()
    };
    fixture.database.execute(&set_format(99)).await.unwrap();
    // 隔离期按之后那次领取的 lease_for 计；先用不会到期的长租约证明仍被隔离，再换 1s 租约轮询到它被放回。
    let mut request = child_claim(2);
    request.limit = 8;
    request.lease_for = crate::service_support::UNTESTED_LEASE;
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(
        claimed
            .iter()
            .map(|record| record.admission.id)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([good_child.task.id, plain.id])
    );
    for record in claimed {
        assert!(
            fixture
                .store
                .finish(
                    record.lease.unwrap(),
                    TaskStatus::Succeeded,
                    "result".into(),
                    Duration::from_secs(60),
                )
                .await
                .unwrap()
        );
    }
    fixture.database.execute(&set_format(1)).await.unwrap();
    assert!(
        fixture
            .store
            .claim(request.clone())
            .await
            .unwrap()
            .is_empty()
    );
    request.lease_for = Duration::from_secs(1);
    let mut retried = Vec::new();
    crate::service_support::until_async(async || {
        retried = fixture.store.claim(request.clone()).await.unwrap();
        !retried.is_empty()
    })
    .await;
    assert_eq!(
        retried
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        [bad_child.task.id]
    );
}

/// 领取统计从已确认结束的前缀之后读起；删除前缀内 child 的任务记录后，同一存储实例的领取直接越过该前缀。
#[tokio::test]
async fn claims_do_not_reread_children_before_the_settled_prefix() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    assert!(
        fixture
            .store
            .renew(root, Duration::from_secs(60))
            .await
            .unwrap()
    );
    let children = (0..8)
        .map(|ordinal| child(root, ordinal, &ordinal.to_string()))
        .collect::<Vec<_>>();
    for child in &children {
        fixture
            .store
            .append_graph_child(child.clone())
            .await
            .unwrap();
    }
    let children = children
        .iter()
        .map(|child| child.task.id)
        .collect::<Vec<_>>();
    for (pair, removed) in [([0, 1], false), ([2, 3], false), ([4, 5], true)] {
        if removed {
            let remove = Query::delete()
                .from_table("kxed_task_records")
                .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
                .and_where(Expr::col("id").is_in(children[..2].iter().map(ToString::to_string)))
                .to_owned();
            fixture.database.execute(&remove).await.unwrap();
        }
        let mut request = child_claim(2);
        request.limit = 4;
        let records = fixture.store.claim(request).await.unwrap();
        let claimed = records
            .iter()
            .map(|record| record.admission.id)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            claimed,
            pair.iter()
                .map(|&ordinal| children[ordinal])
                .collect::<BTreeSet<_>>()
        );
        for record in records {
            assert!(
                fixture
                    .store
                    .finish(
                        record.lease.unwrap(),
                        TaskStatus::Succeeded,
                        "result".into(),
                        Duration::from_secs(60),
                    )
                    .await
                    .unwrap()
            );
        }
    }
}
