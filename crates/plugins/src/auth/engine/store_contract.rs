use super::{
    EntityStore, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy, now_utc_us,
};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, EntityUid};

pub(super) fn graph_nodes() -> [EntityUid; 3] {
    ["a", "b", "c"].map(|id| EntityUid::new("Group", id).unwrap())
}

#[tokio::test]
async fn local_and_replicated_deletes_preserve_only_unrelated_edges() -> Result<(), AuthzError> {
    let nodes = graph_nodes();
    for removed in &nodes {
        for replicate in [true, false] {
            check_deletion(&MemoryEntityStore::new(), &nodes, removed, replicate).await?;
            #[cfg(feature = "seaorm")]
            {
                let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
                let store = super::SqlEntityStore::new(db);
                store.ensure_schema().await?;
                check_deletion(&store, &nodes, removed, replicate).await?;
            }
        }
    }
    Ok(())
}

async fn seed_graph(
    store: &dyn EntityStore,
    nodes: &[EntityUid],
    actor: &Actor,
) -> Result<StoreDelta, AuthzError> {
    for (i, uid) in nodes.iter().enumerate() {
        store
            .upsert_entity(StoredEntity::new(uid.clone()), actor, "录入")
            .await?;
        for parent in &nodes[i + 1..] {
            let edge = StoredEdge::new(uid.clone(), parent.clone(), actor, "归属");
            store.grant_edge(edge, actor, "归属").await?;
        }
    }
    let policy = StoredPolicy {
        id: "read".into(),
        source: "permit(principal, action, resource);".into(),
        enabled: true,
        revision: 0,
    };
    assert_eq!(store.put_policy(policy, actor, "发布").await?, 7);
    store.export_delta(0, now_utc_us()).await
}

pub(super) async fn check_deletion(
    store: &dyn EntityStore,
    nodes: &[EntityUid],
    removed: &EntityUid,
    replicate: bool,
) -> Result<(), AuthzError> {
    let actor = Actor::new("AdminUser", "root").unwrap();
    let now = now_utc_us();
    let snapshot = seed_graph(store, nodes, &actor).await?;
    assert_eq!(snapshot.edges.len(), 3);
    assert!(store.delete_entity(removed, &actor, " ").await.is_err());
    assert_eq!(store.current_revision().await?, snapshot.revision);
    if replicate {
        store.apply_delta(&snapshot).await?;
        store
            .apply_delta(&StoreDelta {
                revision: snapshot.revision + 1,
                deleted_entities: vec![removed.clone()],
                ..StoreDelta::default()
            })
            .await?;
        store.apply_delta(&snapshot).await?;
    } else {
        store.delete_entity(removed, &actor, "移除").await?;
    }
    let live: Vec<_> = nodes
        .iter()
        .filter(|uid| *uid != removed)
        .cloned()
        .collect();
    let edge = StoredEdge::new(live[0].clone(), live[1].clone(), &actor, "归属");
    let exported = store.export_delta(0, now).await?;
    assert_eq!(exported.edges, std::slice::from_ref(&edge));
    assert_eq!(exported.policies.len(), 1);
    assert_eq!(exported.policies[0].source, snapshot.policies[0].source);
    assert_eq!(
        store.list_entities_by_type("Group").await?,
        live.into_iter().map(StoredEntity::new).collect::<Vec<_>>()
    );
    let root = std::slice::from_ref(&edge.child);
    assert_eq!(store.load_closure(root, now).await?.len(), 2);
    for uid in nodes {
        let children = store.list_edges_by_parent(uid, now).await?;
        let parents = store.list_edges_by_child(uid, now).await?;
        assert_eq!(children.first(), (&edge.parent == uid).then_some(&edge));
        assert_eq!(parents.first(), (&edge.child == uid).then_some(&edge));
        assert!(children.len() <= 1 && parents.len() <= 1);
    }
    if replicate {
        store
            .apply_delta(&StoreDelta {
                revision: snapshot.revision + 2,
                deleted_edges: vec![(edge.child.clone(), edge.parent.clone())],
                ..StoreDelta::default()
            })
            .await?;
        assert_eq!(store.authoritative_revision().await?, snapshot.revision + 2);
    } else {
        store
            .revoke_edge(&edge.child, &edge.parent, &actor, "撤销")
            .await?;
    }
    assert_eq!(store.load_closure(root, now).await?.len(), 1);
    assert!(store.export_delta(0, now).await?.edges.is_empty());
    assert!(
        store
            .list_edges_by_child(&edge.child, now)
            .await?
            .is_empty()
    );
    assert!(
        store
            .list_edges_by_parent(&edge.parent, now)
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn empty_full_snapshot_clears_memory_policies_but_empty_delta_keeps_them()
-> Result<(), AuthzError> {
    check_policies(&MemoryEntityStore::new()).await
}

#[cfg(feature = "seaorm")]
#[tokio::test]
async fn empty_full_snapshot_clears_sql_policies_but_empty_delta_keeps_them()
-> Result<(), AuthzError> {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let store = super::SqlEntityStore::new(db);
    store.ensure_schema().await?;
    check_policies(&store).await
}

#[cfg(feature = "seaorm")]
pub(super) async fn check_concurrent_revisions(store: std::sync::Arc<super::SqlEntityStore>) {
    const WRITERS: u64 = 8;
    const ROUNDS: u64 = 5;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(WRITERS as usize));
    let writers = (0..WRITERS).map(|writer| {
        let (store, barrier) = (store.clone(), barrier.clone());
        tokio::spawn(async move {
            let actor = Actor::system();
            let mut published = Vec::new();
            barrier.wait().await;
            for round in 0..ROUNDS {
                let id = format!("{writer}-{round}");
                let entity = StoredEntity::new(EntityUid::new("Group", id.clone()).unwrap());
                store.upsert_entity(entity, &actor, "录入").await.unwrap();
                let policy = StoredPolicy {
                    id,
                    source: "permit(principal, action, resource);".into(),
                    enabled: true,
                    revision: 0,
                };
                published.push(store.put_policy(policy, &actor, "发布").await.unwrap());
            }
            published
        })
    });
    let mut published: Vec<u64> = futures_util::future::join_all(writers)
        .await
        .into_iter()
        .flat_map(|joined| joined.unwrap())
        .collect();
    published.sort_unstable();
    published.dedup();
    assert_eq!(published.len() as u64, WRITERS * ROUNDS, "{published:?}");
    // 每次写入各占一个号，最大值等于写入总数才说明实体与策略之间也没有撞号。
    assert_eq!(
        store.current_revision().await.unwrap(),
        2 * WRITERS * ROUNDS
    );
}

pub(super) async fn check_policies(store: &dyn EntityStore) -> Result<(), AuthzError> {
    let mut revision = store.authoritative_revision().await?;
    for count in 1..=4 {
        revision += 1;
        let policies: Vec<_> = (0..count)
            .map(|id| StoredPolicy {
                id: format!("read-{id}"),
                source: "permit(principal, action, resource);".into(),
                enabled: true,
                revision,
            })
            .collect();
        store
            .apply_delta(&StoreDelta {
                revision,
                is_full: true,
                policies: policies.clone(),
                ..StoreDelta::default()
            })
            .await?;
        assert_eq!(store.list_policies().await?.len(), count);
        for is_full in [false, true] {
            revision += 1;
            store
                .apply_delta(&StoreDelta {
                    revision,
                    is_full,
                    ..StoreDelta::default()
                })
                .await?;
            let mut visible = store.list_policies().await?;
            visible.sort_by(|a, b| a.id.cmp(&b.id));
            let expected = if is_full { &[][..] } else { &policies };
            assert_eq!(visible, expected, "revision={revision}, full={is_full}");
        }
    }
    Ok(())
}
