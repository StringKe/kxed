use super::{admission, child, child_claim, children, definition, root, DatabaseFixture};
use kxed_task::storage::{
    GraphAppendOutcome, GraphChildBatch, GraphChildEntry, GraphStore, TaskStore, GRAPH_APPEND_BATCH,
};
use kxed_task::{TaskId, TaskMode, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

#[tokio::test]
async fn a_claim_skips_a_graph_whose_root_is_locked_elsewhere() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to skip");
        return;
    }
    let root = root(&fixture, definition(TaskMode::Map)).await;
    for ordinal in 0..2 {
        fixture
            .store
            .append_graph_child(child(root, ordinal, &ordinal.to_string()))
            .await
            .unwrap();
    }
    let mut unrelated = admission();
    unrelated.task_type = definition(TaskMode::Map).child_type;
    fixture.store.admit(unrelated.clone()).await.unwrap();
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let claimer = fixture.reconnect().await;
    let claimed = tokio::time::timeout(Duration::from_secs(2), claimer.claim(child_claim(2)))
        .await
        .expect("claim waited for a graph root locked elsewhere")
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, unrelated.id);
    blocker.rollback().await.unwrap();
    let children = claimer.claim(child_claim(3)).await.unwrap();
    assert_eq!(children.len(), 2);
}

/// 被锁住 root 的 child 排在队头时，领取不能逐页重新挑到它们，排在其后的就绪任务要在一次领取内拿到。
#[tokio::test]
async fn children_of_a_root_locked_elsewhere_do_not_delay_later_ready_tasks() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to skip");
        return;
    }
    let mut definition = definition(TaskMode::Map);
    definition.max_children = 4096;
    definition.max_bytes = 4096 * 2048;
    let root = root(&fixture, definition).await;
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
        let batch = GraphChildBatch { root, children };
        assert_eq!(
            fixture.store.append_graph_children(batch).await.unwrap(),
            GraphAppendOutcome::Inserted
        );
    }
    let mut ready = admission();
    ready.due_unix_millis = 1;
    fixture.store.admit(ready.clone()).await.unwrap();
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let mut request = child_claim(2);
    request
        .declarations
        .push(super::super::support::declaration());
    request.limit = 1;
    let claimer = fixture.reconnect().await;
    let claimed = claimer.claim(request).await.unwrap();
    assert_eq!(
        claimed
            .iter()
            .map(|record| record.admission.id)
            .collect::<Vec<_>>(),
        [ready.id]
    );
    blocker.rollback().await.unwrap();
}

/// 首页放行 child 后 MySQL 先提交以交还 root 锁；同一次领取仍要越过配额已满的 child 领满余额。
#[tokio::test]
async fn one_claim_fills_its_limit_after_committing_children_of_a_root_it_locked() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let mut children = Vec::new();
    for ordinal in 0..16 {
        let request = child(root, ordinal, &ordinal.to_string());
        children.push(request.task.id);
        fixture.store.append_graph_child(request).await.unwrap();
    }
    let mut ready = Vec::new();
    for _ in 0..2 {
        let mut task = admission();
        task.task_type = definition(TaskMode::Map).child_type;
        task.due_unix_millis = 1;
        ready.push(task.id);
        fixture.store.admit(task).await.unwrap();
    }
    let mut request = child_claim(2);
    request.limit = 4;
    let claimed = fixture.store.claim(request).await.unwrap();
    let ids = claimed
        .iter()
        .map(|record| record.admission.id)
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
    assert!(ready.iter().all(|id| ids.contains(id)), "{ids:?}");
    assert_eq!(ids.iter().filter(|id| children.contains(id)).count(), 2);
    assert!(claimed.iter().all(|record| record.lease.is_some()));
}

/// 首页放行多张图的 child 后提交，续领从下一页接着读：每张图仍守住在途上限，排在所有 child 之后的就绪任务在同一次领取内领到。
#[tokio::test]
async fn a_claim_resumed_after_committing_several_graphs_keeps_each_in_flight_budget() {
    let fixture = DatabaseFixture::new().await;
    let mut limited = definition(TaskMode::Map);
    limited.max_in_flight = 1;
    let mut owners = HashMap::<TaskId, TaskId>::new();
    for _ in 0..4 {
        let root = root(&fixture, limited.clone()).await;
        for ordinal in 0..8 {
            let request = child(root, ordinal, &ordinal.to_string());
            owners.insert(request.task.id, root.id);
            fixture.store.append_graph_child(request).await.unwrap();
        }
    }
    let mut ready = BTreeSet::new();
    for _ in 0..4 {
        let mut task = admission();
        task.task_type = definition(TaskMode::Map).child_type;
        task.due_unix_millis = 1;
        ready.insert(task.id);
        fixture.store.admit(task).await.unwrap();
    }
    let mut request = child_claim(2);
    request.limit = 8;
    let claimed = fixture.store.claim(request).await.unwrap();
    assert!(claimed.iter().all(|record| record.lease.is_some()));
    let ids = claimed
        .iter()
        .map(|record| record.admission.id)
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 8);
    assert!(ready.is_subset(&ids), "{ids:?}");
    let roots = ids
        .iter()
        .filter_map(|id| owners.get(id))
        .collect::<Vec<_>>();
    assert_eq!(roots.len(), 4);
    assert_eq!(roots.iter().collect::<BTreeSet<_>>().len(), 4);
}

#[tokio::test]
async fn graph_reads_do_not_wait_for_a_root_locked_elsewhere() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() == DbBackend::Sqlite {
        eprintln!("SKIP: SQLite serializes writers and has no row locks to wait on");
        return;
    }
    let root = root(&fixture, definition(TaskMode::Map)).await;
    for ordinal in 0..2 {
        fixture
            .store
            .append_graph_child(child(root, ordinal, &ordinal.to_string()))
            .await
            .unwrap();
    }
    let blocker = fixture.database.begin().await.unwrap();
    let lock = Query::select()
        .column("id")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .lock_exclusive()
        .to_owned();
    assert!(blocker.query_one(&lock).await.unwrap().is_some());
    let reader = fixture.reconnect().await;
    let (progress, children) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            reader.graph_progress(root),
            reader.graph_children(children(root))
        )
    })
    .await
    .expect("graph read waited for a root locked elsewhere");
    let progress = progress.unwrap().unwrap();
    assert_eq!(progress.graph.emitted, 2);
    assert_eq!(progress.terminal_children, 0);
    assert_eq!(children.unwrap().unwrap().len(), 2);
    blocker.rollback().await.unwrap();
}

/// 协调者按存储轮询间隔读进度；SQLite 上进度与结果页若要写锁，会与所有写入排队并在单连接下拖过控制期限。
#[tokio::test]
async fn sqlite_graph_reads_do_not_wait_for_a_writer_elsewhere() {
    let fixture = DatabaseFixture::new().await;
    if fixture.database.get_database_backend() != DbBackend::Sqlite {
        eprintln!("SKIP: row-lock databases are covered by the root lock case");
        return;
    }
    let root = root(&fixture, definition(TaskMode::Map)).await;
    for ordinal in 0..2 {
        fixture
            .store
            .append_graph_child(child(root, ordinal, &ordinal.to_string()))
            .await
            .unwrap();
    }
    let blocker = fixture.database.begin().await.unwrap();
    let write = Query::update()
        .table("kxed_task_records")
        .value("lease_until", Expr::col("lease_until"))
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(root.id.to_string()))
        .to_owned();
    assert_eq!(blocker.execute(&write).await.unwrap().rows_affected(), 1);
    let reader = fixture.reconnect().await;
    let (progress, children) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            reader.graph_progress(root),
            reader.graph_children(children(root))
        )
    })
    .await
    .expect("graph read waited for a SQLite writer");
    assert_eq!(progress.unwrap().unwrap().graph.emitted, 2);
    assert_eq!(children.unwrap().unwrap().len(), 2);
    blocker.rollback().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_graph_claimers_keep_the_in_flight_budget_and_window() {
    let fixture = DatabaseFixture::new().await;
    let mut limited = definition(TaskMode::Map);
    limited.max_in_flight = 3;
    limited.reorder_window = 4;
    let root = root(&fixture, limited).await;
    assert!(fixture
        .store
        .renew(root, Duration::from_secs(60))
        .await
        .unwrap());
    let mut ordinals = HashMap::<TaskId, u32>::new();
    for ordinal in 0..12 {
        let request = child(root, ordinal, &ordinal.to_string());
        ordinals.insert(request.task.id, ordinal);
        fixture.store.append_graph_child(request).await.unwrap();
    }
    let mut claimers = Vec::new();
    for _ in 0..4 {
        claimers.push(fixture.reconnect().await);
    }
    let mut unfinished = (0..12).collect::<BTreeSet<u32>>();
    for _ in 0..64 {
        let Some(&first_pending) = unfinished.first() else {
            break;
        };
        let rounds = claimers
            .iter()
            .enumerate()
            .map(|(owner, store)| store.claim(child_claim(owner as u8 + 2)));
        let claimed = futures_util::future::join_all(rounds)
            .await
            .into_iter()
            .flat_map(Result::unwrap)
            .collect::<Vec<_>>();
        assert!(
            claimed.len() <= 3,
            "claimed {} children at once",
            claimed.len()
        );
        for record in claimed {
            let ordinal = ordinals[&record.admission.id];
            assert!(
                ordinal < first_pending + 4,
                "ordinal {ordinal} escaped the window"
            );
            fixture
                .store
                .finish(
                    record.lease.unwrap(),
                    TaskStatus::Succeeded,
                    "done".into(),
                    Duration::from_secs(10),
                )
                .await
                .unwrap();
            assert!(unfinished.remove(&ordinal));
        }
    }
    assert!(
        unfinished.is_empty(),
        "children left unclaimed: {unfinished:?}"
    );
}
