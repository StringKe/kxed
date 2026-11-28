use super::support::{admission, claim, declaration, DatabaseFixture};
use kxed_runtime::task::storage::{
    GraphChildAdmission, GraphChildrenQuery, GraphDefinition, GraphMapCheckpoint, GraphStore,
    TaskClaim, TaskLease, TaskStore,
};
use kxed_runtime::task::{ChildKey, TaskMode};

mod admission;
mod batch;
mod claim_candidates;
mod claim_locking;
mod concurrency;
mod integrity;
mod lifecycle;
mod retention;
mod root_writes;
mod state_rules;

fn definition(mode: TaskMode) -> GraphDefinition {
    let mut child_type = declaration();
    child_type.kind += 1;
    child_type.name = "graph_child".into();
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

async fn root(fixture: &DatabaseFixture, definition: GraphDefinition) -> TaskLease {
    fixture.store.admit(admission()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .open_graph(lease, definition)
        .await
        .unwrap()
        .unwrap();
    lease
}

fn child(root: TaskLease, ordinal: u32, key: &str) -> GraphChildAdmission {
    let mut task = admission();
    task.task_type = definition(TaskMode::Map).child_type;
    GraphChildAdmission {
        root,
        ordinal,
        key: ChildKey::new(key).unwrap(),
        task,
    }
}

fn child_claim(owner: u8) -> TaskClaim {
    let mut request = claim(owner);
    request.declarations = vec![definition(TaskMode::Map).child_type];
    request
}

fn children(root: TaskLease) -> GraphChildrenQuery {
    GraphChildrenQuery {
        root,
        after: None,
        limit: 64,
    }
}

fn checkpoint(root: TaskLease, emitted: u32) -> GraphMapCheckpoint {
    GraphMapCheckpoint {
        root,
        emitted,
        mapper_state: Some("post-map-state".into()),
    }
}
