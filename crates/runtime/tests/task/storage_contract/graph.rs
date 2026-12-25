use super::{RETENTION, Store, checkpoint, child, child_claim, children, claim, definition, root};
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{GraphAppendOutcome, GraphPhase, TaskStoreError};
use kxed_runtime::task::{TaskMode, TaskStatus};

pub async fn children_replay_and_seal_rules(store: Store, other: Store) {
    let root = root(&*store, TaskMode::Map).await;
    let first = child(root, 0);
    assert_eq!(
        store.append_graph_child(first.clone()).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert_eq!(
        other.append_graph_child(first.clone()).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    let mut changed = first.clone();
    changed.task.input = "different".into();
    assert_eq!(
        other.append_graph_child(changed).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(
        store.append_graph_child(child(root, 1)).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert_eq!(
        store.seal_graph(root, 1).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert!(store.seal_graph(root, 2).await.unwrap());
    assert_eq!(
        other.append_graph_child(first.clone()).await.unwrap(),
        GraphAppendOutcome::Existing
    );
    assert_eq!(
        other.append_graph_child(child(root, 2)).await.unwrap(),
        GraphAppendOutcome::Sealed
    );
    let progress = other.graph_progress(root).await.unwrap().unwrap();
    assert!(progress.graph.sealed);
    assert_eq!(progress.graph.emitted, 2);
    assert_eq!(progress.terminal_children, 0);
    let listed = other
        .graph_children(children(root, None, 64))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].task.admission.id, first.task.id);
}

pub async fn map_reduce_phases_survive_reconnection(store: Store, other: Store) {
    let root = root(&*store, TaskMode::MapReduce).await;
    let request = child(root, 0);
    store.append_graph_child(request.clone()).await.unwrap();
    assert_eq!(
        store.checkpoint_graph_map(checkpoint(root, 1)).await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert_eq!(
        store
            .finish(root, TaskStatus::Succeeded, "early".into(), RETENTION)
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(store.seal_graph(root, 1).await.unwrap());
    assert_eq!(
        other.checkpoint_graph_map(checkpoint(root, 2)).await,
        Err(TaskStoreError::IdempotencyConflict)
    );
    assert_eq!(
        other
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .graph
            .phase,
        GraphPhase::Mapping
    );
    assert!(
        store
            .checkpoint_graph_map(checkpoint(root, 1))
            .await
            .unwrap()
    );
    assert_eq!(
        other.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::WaitingChildren
    );
    assert_eq!(
        other.begin_graph_reduce(root).await,
        Err(TaskStoreError::InvalidRecord)
    );
    let progress = other.graph_progress(root).await.unwrap().unwrap();
    assert_eq!(progress.graph.phase, GraphPhase::Waiting);
    assert_eq!(
        progress.graph.mapper_state.as_deref(),
        Some(&b"mapper-state"[..])
    );
    let lease = other
        .claim(child_claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert!(
        other
            .finish(
                lease,
                TaskStatus::Succeeded,
                "child-result".into(),
                RETENTION
            )
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .terminal_children,
        1
    );
    assert_eq!(
        store
            .finish(root, TaskStatus::Succeeded, "early".into(), RETENTION)
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    assert!(other.begin_graph_reduce(root).await.unwrap());
    assert!(
        store
            .checkpoint_graph_map(checkpoint(root, 1))
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .graph_progress(root)
            .await
            .unwrap()
            .unwrap()
            .graph
            .phase,
        GraphPhase::Reducing
    );
    assert_eq!(
        store.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::Reducing
    );
    for _ in 0..2 {
        let listed = other
            .graph_children(children(root, None, 64))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(listed[0].task.admission.id, request.task.id);
        assert_eq!(listed[0].task.result.as_deref(), Some(&b"child-result"[..]));
    }
    assert!(
        store
            .finish(root, TaskStatus::Succeeded, "root-result".into(), RETENTION)
            .await
            .unwrap()
    );
    let finished = other.get(root.id).await.unwrap().unwrap();
    assert_eq!(finished.status, TaskStatus::Succeeded);
    assert_eq!(finished.result.as_deref(), Some(&b"root-result"[..]));
}

pub async fn a_replaced_root_owner_is_fenced(store: Store, other: Store) {
    let root = root(&*store, TaskMode::MapReduce).await;
    assert!(store.release(root).await.unwrap());
    let next = other
        .claim(claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_eq!(next.id, root.id);
    assert!(next.generation > root.generation);
    assert!(!store.seal_graph(root, 0).await.unwrap());
    assert!(
        !store
            .checkpoint_graph_map(checkpoint(root, 0))
            .await
            .unwrap()
    );
    assert!(!store.begin_graph_reduce(root).await.unwrap());
    assert!(store.graph_progress(root).await.unwrap().is_none());
    assert!(
        store
            .graph_children(children(root, None, 64))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.append_graph_child(child(root, 0)).await.unwrap(),
        GraphAppendOutcome::Fenced
    );
    assert!(
        store
            .open_graph(root, definition(TaskMode::MapReduce))
            .await
            .unwrap()
            .is_none()
    );
    other
        .open_graph(next, definition(TaskMode::MapReduce))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        other.append_graph_child(child(next, 0)).await.unwrap(),
        GraphAppendOutcome::Inserted
    );
    assert_eq!(
        other
            .graph_progress(next)
            .await
            .unwrap()
            .unwrap()
            .graph
            .emitted,
        1
    );
}

pub async fn a_released_root_is_queued_and_reopens_in_its_phase(store: Store, other: Store) {
    let root = root(&*store, TaskMode::MapReduce).await;
    store.append_graph_child(child(root, 0)).await.unwrap();
    assert!(store.seal_graph(root, 1).await.unwrap());
    assert!(
        store
            .checkpoint_graph_map(checkpoint(root, 1))
            .await
            .unwrap()
    );
    assert!(store.release(root).await.unwrap());
    assert_eq!(
        other.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::Queued
    );
    let claimed = other.claim(claim(2)).await.unwrap().pop().unwrap();
    let reopened = other
        .open_graph(claimed.lease.unwrap(), definition(TaskMode::MapReduce))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.phase, GraphPhase::Waiting);
    assert_eq!(reopened.emitted, 1);
    assert_eq!(
        store.get(root.id).await.unwrap().unwrap().status,
        TaskStatus::WaitingChildren
    );
}

pub async fn child_pages_are_contiguous(store: Store, other: Store) {
    let root = root(&*store, TaskMode::Map).await;
    let requests = (0..5)
        .map(|ordinal| child(root, ordinal))
        .collect::<Vec<_>>();
    for request in &requests {
        store.append_graph_child(request.clone()).await.unwrap();
    }
    let mut after = None;
    let mut seen = Vec::new();
    loop {
        let page = other
            .graph_children(children(root, after, 2))
            .await
            .unwrap()
            .unwrap();
        assert!(page.len() <= 2);
        let Some(last) = page.last() else { break };
        after = Some(last.ordinal);
        seen.extend(page.iter().map(|item| {
            (
                item.ordinal,
                item.key.as_str().to_owned(),
                item.task.admission.id,
            )
        }));
    }
    let expected = requests
        .iter()
        .map(|request| {
            (
                request.ordinal,
                request.key.as_str().to_owned(),
                request.task.id,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(seen, expected);
}

pub async fn cancelling_the_root_revokes_unfinished_children(store: Store, other: Store) {
    let root = root(&*store, TaskMode::Map).await;
    let request = child(root, 0);
    store.append_graph_child(request.clone()).await.unwrap();
    let lease = other
        .claim(child_claim(2))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_eq!(
        store
            .cancel(root.id, "root-cancelled".into(), RETENTION, Actor::system())
            .await
            .unwrap(),
        Some(TaskStatus::Cancelled)
    );
    let revoked = other.get(request.task.id).await.unwrap().unwrap();
    assert_eq!(revoked.status, TaskStatus::Cancelled);
    assert_eq!(revoked.result.as_deref(), Some(&b"child-cancelled"[..]));
    assert!(!other.renew(lease, RETENTION).await.unwrap());
    assert!(
        !other
            .finish(lease, TaskStatus::Succeeded, "late".into(), RETENTION)
            .await
            .unwrap()
    );
    assert!(other.claim(child_claim(3)).await.unwrap().is_empty());
    assert!(store.graph_progress(root).await.unwrap().is_none());
}
