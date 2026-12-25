use crate::auth::engine::closure_cache;
use crate::auth::engine::{
    CedarAuthorizer, EntityStore, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity,
    StoredPolicy,
};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, Authorizer, AuthzError, AuthzRequest, BoxFuture, EntityTypeSchema, EntityUid,
    PrincipalUid, SchemaRegistry,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn order_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("User").with_member_of(["Role"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Role")).unwrap();
    reg.register_entity(EntityTypeSchema::new("Order")).unwrap();
    reg.register_action(ActionSchema {
        id: "Order::Action::\"View\"".to_owned(),
        namespace: "Order".to_owned(),
        name: "View".to_owned(),
        principal_types: vec!["User".to_owned()],
        resource_types: vec!["Order".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();
    reg
}

struct CountingStore {
    inner: MemoryEntityStore,
    load_calls: AtomicUsize,
}

impl CountingStore {
    fn new() -> Self {
        Self {
            inner: MemoryEntityStore::new(),
            load_calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.load_calls.load(Ordering::SeqCst)
    }
}

impl EntityStore for CountingStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        self.load_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.load_closure(roots, now_us)
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        self.inner.upsert_entity(entity, actor, reason)
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        self.inner.delete_entity(uid, actor, reason)
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        self.inner.grant_edge(edge, actor, reason)
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        self.inner.revoke_edge(child, parent, actor, reason)
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        self.inner.list_policies()
    }

    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        self.inner.put_policy(policy, actor, reason)
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        self.inner.current_revision()
    }

    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        self.inner.authority_id()
    }

    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        self.inner.authoritative_state()
    }

    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        self.inner.list_entities_by_type(entity_type)
    }

    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        self.inner.list_edges_by_child(child, now_us)
    }

    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>> {
        self.inner.list_edges_by_parent(parent, now_us)
    }

    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>> {
        self.inner.export_delta(since_revision, now_us)
    }

    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>> {
        self.inner.apply_delta(delta)
    }
}

#[tokio::test]
async fn closure_cache_hits_within_scope_and_invalidates_on_mutations() {
    let policy = r#"
        @id("allow-role-view")
        permit(
            principal in Role::"editor",
            action == Order::Action::"View",
            resource is Order
        );
    "#;
    let counting = Arc::new(CountingStore::new());
    let store: Arc<dyn EntityStore> = counting.clone();
    let authorizer = CedarAuthorizer::build(&order_registry(), policy, store.clone()).unwrap();

    let user = PrincipalUid::new("User", "u-1").unwrap();
    let role = EntityUid::new("Role", "editor").unwrap();
    let order = EntityUid::new("Order", "ord-1").unwrap();
    let actor = Actor::system();

    closure_cache::scope(async {
        let req = AuthzRequest::new(user.clone(), "Order::Action::\"View\"")
            .with_resource(order.clone(), Default::default());

        // 首次 inspect 查库并缓存闭包，判定拒绝。
        assert!(!authorizer.inspect(&req).await.unwrap().is_allowed());
        assert_eq!(counting.calls(), 1);

        // 同请求作用域内重复 inspect 直接命中闭包缓存，不再访问底层 store。
        assert!(!authorizer.inspect(&req).await.unwrap().is_allowed());
        assert!(!authorizer.inspect(&req).await.unwrap().is_allowed());
        assert_eq!(counting.calls(), 1);

        // 授予角色边后缓存即时失效，再次 inspect 重新查库并立即放行。
        store
            .grant_edge(
                StoredEdge::new(user.clone(), role.clone(), &actor, "grant editor"),
                &actor,
                "grant editor",
            )
            .await
            .unwrap();
        assert!(authorizer.inspect(&req).await.unwrap().is_allowed());
        assert_eq!(counting.calls(), 2);

        // 命中新缓存后再次 inspect 不再查库。
        assert!(authorizer.inspect(&req).await.unwrap().is_allowed());
        assert_eq!(counting.calls(), 2);

        // apply_delta 同样触发缓存失效。
        let delta = StoreDelta {
            revision: 99,
            is_full: true,
            ..Default::default()
        };
        store.apply_delta(&delta).await.unwrap();
        assert!(!authorizer.inspect(&req).await.unwrap().is_allowed());
        assert_eq!(counting.calls(), 3);
    })
    .await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_entity_store_creates_parent_and_revision_indexes_and_batches_apply_delta() {
    use crate::auth::engine::{AUTH_EDGES_TABLE, SqlEntityStore};
    use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlEntityStore::new(db.clone());
    store.ensure_schema().await.unwrap();
    store.ensure_schema().await.unwrap();

    let expected = [
        (
            store.tables().edges_parent_index(),
            vec!["parent_type", "parent_id", "deleted_at"],
        ),
        (store.tables().entities_revision_index(), vec!["revision"]),
        (store.tables().edges_revision_index(), vec!["revision"]),
        (store.tables().policies_revision_index(), vec!["revision"]),
    ];
    for (idx_name, expected_cols) in expected {
        let rows = db
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("PRAGMA index_info('{idx_name}')"),
            ))
            .await
            .unwrap();
        let cols: Vec<String> = rows
            .into_iter()
            .map(|r| r.try_get::<String>("", "name").unwrap())
            .collect();
        let expected_vec: Vec<String> = expected_cols.into_iter().map(str::to_owned).collect();
        assert_eq!(cols, expected_vec, "index {idx_name} columns mismatch");
    }

    let mysql_ddl = SqlEntityStore::edges_table_ddl(
        DbBackend::MySql,
        AUTH_EDGES_TABLE,
        &store.tables().edges_child_index(),
    );
    assert!(mysql_ddl.contains(&format!(
        "INDEX {} (parent_type, parent_id, deleted_at)",
        store.tables().edges_parent_index()
    )));
    assert!(mysql_ddl.contains(&format!(
        "INDEX {} (revision)",
        store.tables().edges_revision_index()
    )));

    // 验证批量 apply_delta（全量 + 增量覆盖 + 软删除）
    let actor = Actor::system();
    let u1 = EntityUid::new("User", "u1").unwrap();
    let u2 = EntityUid::new("User", "u2").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    let full = StoreDelta {
        revision: 1,
        is_full: true,
        entities: vec![StoredEntity::new(u1.clone()), StoredEntity::new(u2.clone())],
        edges: vec![
            StoredEdge::new(u1.clone(), role.clone(), &actor, "sync"),
            StoredEdge::new(u2.clone(), role.clone(), &actor, "sync"),
        ],
        policies: vec![StoredPolicy {
            id: "p1".to_owned(),
            source: "permit(principal, action, resource);".to_owned(),
            revision: 1,
            enabled: true,
        }],
        ..Default::default()
    };
    store.apply_delta(&full).await.unwrap();
    assert_eq!(store.list_edges_by_parent(&role, 0).await.unwrap().len(), 2);

    let inc = StoreDelta {
        revision: 2,
        is_full: false,
        deleted_entities: vec![u2.clone()],
        ..Default::default()
    };
    store.apply_delta(&inc).await.unwrap();
    let remaining = store.list_edges_by_parent(&role, 0).await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].child, u1);
}
