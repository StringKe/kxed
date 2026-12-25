use super::{RECORDS, admin, audit_row, by, held, probe, user};
use crate::support::{DatabaseFixture, admission, declaration};
use kxed_runtime::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildEntry, GraphDefinition,
    GraphMapCheckpoint, GraphStore, TaskClaim, TaskLease, TaskStore,
};
use kxed_runtime::task::{ChildKey, TaskMode, TaskStatus};
use std::time::Duration;

const GRAPHS: &str = "kxed_task_graphs";
const CHILDREN: &str = "kxed_task_graph_children";

fn definition(mode: TaskMode) -> GraphDefinition {
    let mut child_type = declaration();
    child_type.kind += 1;
    child_type.name = "audited_child".into();
    GraphDefinition {
        mode,
        child_type,
        child_result_bytes: 1024,
        max_children: 16,
        max_bytes: 32_768,
        max_in_flight: 2,
        reorder_window: 2,
        cancelled_child_result: "child-cancelled".into(),
    }
}

/// root 由 user 42 提交，子任务由 user 43 提交，两者区分图记录与子任务各自的创建者。
async fn root(fixture: &DatabaseFixture, mode: TaskMode) -> TaskLease {
    let mut task = admission();
    task.actor = user("42");
    fixture.store.admit(task).await.unwrap();
    let lease = fixture
        .store
        .claim(held(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .open_graph(lease, definition(mode))
        .await
        .unwrap()
        .unwrap();
    lease
}

fn child(root: TaskLease, key: &str) -> GraphChildAdmission {
    let mut task = admission();
    task.task_type = definition(TaskMode::Map).child_type;
    task.actor = user("43");
    GraphChildAdmission {
        root,
        ordinal: 0,
        key: ChildKey::new(key).unwrap(),
        task,
    }
}

fn child_claim(owner: u8) -> TaskClaim {
    let mut request = held(owner);
    request.declarations = vec![definition(TaskMode::Map).child_type];
    request
}

#[tokio::test]
async fn graph_phases_record_the_root_submitter_and_children_keep_their_own() {
    let fixture = DatabaseFixture::new().await;
    let database = &fixture.database;
    let root = root(&fixture, TaskMode::MapReduce).await;
    let key = root.id.to_string();
    let opened = audit_row(database, &fixture.namespace, GRAPHS, "root_id", key.clone()).await;
    assert_eq!(opened.created_by, by(42, "user"));
    assert_eq!(opened.updated_by, by(42, "user"));
    let root_row = audit_row(database, &fixture.namespace, RECORDS, "id", key.clone()).await;
    assert_eq!(root_row.updated_by, by(42, "user"));

    probe(&fixture, GRAPHS, "root_id", key.clone()).await;
    let request = child(root, "first");
    assert_eq!(
        fixture
            .store
            .append_graph_child(request.clone())
            .await
            .unwrap(),
        GraphAppendOutcome::Inserted
    );
    let appended = audit_row(database, &fixture.namespace, GRAPHS, "root_id", key.clone()).await;
    assert_eq!(appended.updated_by, by(42, "user"));
    let child_id = request.task.id.to_string();
    let child_row = audit_row(
        database,
        &fixture.namespace,
        RECORDS,
        "id",
        child_id.clone(),
    )
    .await;
    assert_eq!(child_row.created_by, by(43, "user"));
    assert_eq!(child_row.updated_by, by(43, "user"));
    let link = audit_row(
        database,
        &fixture.namespace,
        CHILDREN,
        "task_id",
        child_id.clone(),
    )
    .await;
    assert_eq!(link.created_by, by(43, "user"));
    let stored = fixture.store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("43"));

    probe(&fixture, GRAPHS, "root_id", key.clone()).await;
    assert!(fixture.store.seal_graph(root, 1).await.unwrap());
    let sealed = audit_row(database, &fixture.namespace, GRAPHS, "root_id", key.clone()).await;
    assert_eq!(sealed.updated_by, by(42, "user"));

    probe(&fixture, GRAPHS, "root_id", key.clone()).await;
    probe(&fixture, RECORDS, "id", key.clone()).await;
    let checkpoint = GraphMapCheckpoint {
        root,
        emitted: 1,
        mapper_state: Some("post-map-state".into()),
    };
    assert!(
        fixture
            .store
            .checkpoint_graph_map(checkpoint)
            .await
            .unwrap()
    );
    let mapped = audit_row(database, &fixture.namespace, GRAPHS, "root_id", key.clone()).await;
    assert_eq!(mapped.updated_by, by(42, "user"));
    let root_row = audit_row(database, &fixture.namespace, RECORDS, "id", key.clone()).await;
    assert_eq!(root_row.updated_by, by(42, "user"));

    let lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    assert!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                "result".into(),
                Duration::from_secs(60)
            )
            .await
            .unwrap()
    );
    let child_row = audit_row(database, &fixture.namespace, RECORDS, "id", child_id).await;
    assert_eq!(child_row.updated_by, by(43, "user"));

    probe(&fixture, GRAPHS, "root_id", key.clone()).await;
    probe(&fixture, RECORDS, "id", key.clone()).await;
    assert!(fixture.store.begin_graph_reduce(root).await.unwrap());
    let reducing = audit_row(database, &fixture.namespace, GRAPHS, "root_id", key.clone()).await;
    assert_eq!(reducing.updated_by, by(42, "user"));
    let root_row = audit_row(database, &fixture.namespace, RECORDS, "id", key).await;
    assert_eq!(root_row.updated_by, by(42, "user"));
    assert_eq!(root_row.created_by, by(42, "user"));
}

#[tokio::test]
async fn batch_append_stamps_each_child_with_its_own_submitter_and_one_instant() {
    let fixture = DatabaseFixture::new().await;
    let database = &fixture.database;
    let root = root(&fixture, TaskMode::Map).await;
    let opened = audit_row(
        database,
        &fixture.namespace,
        GRAPHS,
        "root_id",
        root.id.to_string(),
    )
    .await;
    assert_eq!(opened.created_at, opened.updated_at);
    let children = ["a", "b", "c"]
        .into_iter()
        .zip(["43", "44", "45"])
        .enumerate()
        .map(|(ordinal, (key, subject))| {
            let mut entry = child(root, key);
            entry.task.actor = user(subject);
            GraphChildEntry {
                ordinal: ordinal as u32,
                key: entry.key,
                task: entry.task,
            }
        })
        .collect::<Vec<_>>();
    let batch = GraphChildBatch {
        root,
        children: children.clone(),
    };
    assert_eq!(
        fixture.store.append_graph_children(batch).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    for (entry, subject) in children.iter().zip([43, 44, 45]) {
        let id = entry.task.id.to_string();
        for (table, key) in [(RECORDS, "id"), (CHILDREN, "task_id")] {
            let written = audit_row(database, &fixture.namespace, table, key, id.clone()).await;
            assert_eq!(written.created_by, by(subject, "user"), "{table}");
            assert_eq!(written.updated_by, by(subject, "user"), "{table}");
            assert_eq!(written.created_at, written.updated_at, "{table}");
            assert_eq!(written.deleted_at, None, "{table}");
        }
        let stored = fixture.store.get(entry.task.id).await.unwrap().unwrap();
        assert_eq!(stored.admission.actor, entry.task.actor);
    }
}

#[tokio::test]
async fn closing_children_records_the_caller_on_cancel_and_each_submitter_on_failure() {
    let fixture = DatabaseFixture::new().await;
    let database = &fixture.database;
    let cancelled = root(&fixture, TaskMode::Map).await;
    let request = child(cancelled, "cancelled");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .cancel(
                cancelled.id,
                "root-cancelled".into(),
                Duration::from_secs(60),
                admin()
            )
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    let closed = audit_row(
        database,
        &fixture.namespace,
        RECORDS,
        "id",
        request.task.id.to_string(),
    )
    .await;
    assert_eq!(closed.updated_by, by(9, "admin"));
    assert_eq!(closed.created_by, by(43, "user"));
    let stored = fixture.store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Cancelled);

    let failed = root(&fixture, TaskMode::Map).await;
    let request = child(failed, "failed");
    fixture
        .store
        .append_graph_child(request.clone())
        .await
        .unwrap();
    let child_id = request.task.id.to_string();
    probe(&fixture, RECORDS, "id", child_id.clone()).await;
    assert!(
        fixture
            .store
            .finish(
                failed,
                TaskStatus::Failed,
                "root-failed".into(),
                Duration::from_secs(60)
            )
            .await
            .unwrap()
    );
    let closed = audit_row(database, &fixture.namespace, RECORDS, "id", child_id).await;
    assert_eq!(closed.updated_by, by(43, "user"));
    let stored = fixture.store.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(stored.status, TaskStatus::Cancelled);
}
