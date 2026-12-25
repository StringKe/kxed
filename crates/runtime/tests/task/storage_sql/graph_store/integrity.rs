use super::{DatabaseFixture, child, child_claim, children, definition, root};
use crate::support::{admission, claim};
use kxed_runtime::task::storage::{GraphStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskMode, TaskStatus};
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use std::time::Duration;

#[tokio::test]
async fn paginated_results_are_contiguous_and_a_missing_task_or_link_fails_closed() {
    let fixture = DatabaseFixture::new().await;
    let root = root(&fixture, definition(TaskMode::Map)).await;
    let requests = (0..3)
        .map(|ordinal| child(root, ordinal, &ordinal.to_string()))
        .collect::<Vec<_>>();
    for request in &requests {
        fixture
            .store
            .append_graph_child(request.clone())
            .await
            .unwrap();
    }
    let mut page = children(root);
    page.limit = 1;
    for ordinal in 0..3 {
        let records = fixture.store.graph_children(page).await.unwrap().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].ordinal, ordinal);
        page.after = Some(ordinal);
    }
    assert!(
        fixture
            .store
            .graph_children(page)
            .await
            .unwrap()
            .unwrap()
            .is_empty()
    );
    let remove = Query::delete()
        .from_table("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(requests[1].task.id.to_string()))
        .to_owned();
    fixture.database.execute(&remove).await.unwrap();
    assert!(matches!(
        fixture.store.graph_children(children(root)).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    assert!(matches!(
        fixture.store.graph_progress(root).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    let remove = Query::delete()
        .from_table("kxed_task_graph_children")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("ordinal").eq(1_i64))
        .to_owned();
    fixture.database.execute(&remove).await.unwrap();
    assert!(matches!(
        fixture.store.graph_children(children(root)).await,
        Err(TaskStoreError::CorruptRecord)
    ));
}

#[tokio::test]
async fn a_reused_root_identifier_cannot_reopen_its_old_graph() {
    let fixture = DatabaseFixture::new().await;
    let old = root(&fixture, definition(TaskMode::Map)).await;
    fixture
        .store
        .append_graph_child(child(old, 0, "old-child"))
        .await
        .unwrap();
    let child_lease = fixture.store.claim(child_claim(2)).await.unwrap()[0]
        .lease
        .unwrap();
    fixture
        .store
        .cancel(
            old.id,
            "cancelled".into(),
            Duration::from_millis(1),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    crate::service_support::until_async(async || {
        fixture.store.get(old.id).await.unwrap().is_none()
    })
    .await;
    let mut next = admission();
    next.id = old.id;
    fixture.store.admit(next).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    assert_ne!(lease.incarnation, old.incarnation);
    let graph = fixture
        .store
        .open_graph(lease, definition(TaskMode::Map))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(graph.emitted, 0);
    assert!(
        fixture
            .store
            .graph_children(children(lease))
            .await
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert!(
        !fixture
            .store
            .finish(
                child_lease,
                TaskStatus::Succeeded,
                "late".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    assert!(fixture.store.graph_progress(old).await.unwrap().is_none());
    for _ in 0..4 {
        fixture.store.prune(1, Duration::ZERO).await.unwrap();
    }
    assert!(fixture.store.graph_progress(lease).await.unwrap().is_some());
}
