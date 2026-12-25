//! WS 切页与 POST 切页的回合级授权缓存与延迟对照基准/回归测试。

use crate::auth::engine::{
    CedarAuthorizer, EntityStore, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity,
    StoredPolicy,
};
use crate::livecell::mesh::scripted::{browser_socket, connect_message};
use crate::livecell::socket::{ForwardSlot, websocket};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, Authorizer, AuthzError, AuthzRequest, BoxFuture, EntityTypeSchema, EntityUid,
    PrincipalUid, SchemaRegistry,
};
use kxed_core::http::ws::WsMessage as Message;
use kxed_livecell::{
    ClientKind, ClientMessage, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    PROTOCOL_VERSION, RenderCtx, RenderSsr, Viewer,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;

struct LatencyCountingStore {
    inner: MemoryEntityStore,
    load_calls: AtomicUsize,
    delay: Duration,
}

impl LatencyCountingStore {
    fn new(delay: Duration) -> Self {
        Self {
            inner: MemoryEntityStore::new(),
            load_calls: AtomicUsize::new(0),
            delay,
        }
    }

    fn calls(&self) -> usize {
        self.load_calls.load(Ordering::SeqCst)
    }

    fn reset(&self) {
        self.load_calls.store(0, Ordering::SeqCst);
    }
}

impl EntityStore for LatencyCountingStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        self.load_calls.fetch_add(1, Ordering::SeqCst);
        let delay = self.delay;
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            self.inner.load_closure(roots, now_us).await
        })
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

async fn setup_authorizer(delay: Duration) -> (Arc<LatencyCountingStore>, Arc<dyn Authorizer>) {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("User").with_member_of(["Role"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Role")).unwrap();
    reg.register_entity(EntityTypeSchema::new("Panel")).unwrap();
    reg.register_action(ActionSchema {
        id: "Panel::Action::\"View\"".to_owned(),
        namespace: "Panel".to_owned(),
        name: "View".to_owned(),
        principal_types: vec!["User".to_owned()],
        resource_types: vec!["Panel".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();

    let store = Arc::new(LatencyCountingStore::new(delay));
    let actor = Actor::system();
    let user = EntityUid::new("User", "admin-1").unwrap();
    let role = EntityUid::new("Role", "superadmin").unwrap();
    let panel = EntityUid::new("Panel", "users").unwrap();
    store
        .upsert_entity(StoredEntity::new(user.clone()), &actor, "seed")
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(role.clone()), &actor, "seed")
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(panel), &actor, "seed")
        .await
        .unwrap();
    store
        .grant_edge(StoredEdge::new(user, role, &actor, "seed"), &actor, "seed")
        .await
        .unwrap();
    let policy = r#"
        @id("allow-superadmin")
        permit(
            principal in Role::"superadmin",
            action == Panel::Action::"View",
            resource is Panel
        );
    "#;
    let entity_store: Arc<dyn EntityStore> = store.clone();
    let authorizer: Arc<dyn Authorizer> =
        Arc::new(CedarAuthorizer::build(&reg, policy, entity_store).unwrap());
    (store, authorizer)
}

struct StartPage;

impl LiveComponent for StartPage {
    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_view::view! {
            <main>"start"</main>
        }
    }
}

struct AuthzHeavyTargetPage {
    authorizer: Arc<dyn Authorizer>,
    checks: usize,
}

impl LiveComponent for AuthzHeavyTargetPage {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        let principal = PrincipalUid::new("User", "admin-1").unwrap();
        let resource = EntityUid::new("Panel", "users").unwrap();
        let req = AuthzRequest::new(principal, "Panel::Action::\"View\"")
            .with_resource(resource, Default::default());
        for _ in 0..self.checks {
            let decision = self.authorizer.authorize(&req).await.unwrap();
            assert!(decision.is_allowed());
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        kxed_view::view! {
            <main>"users-list"</main>
        }
    }
}

/// 验证 WS 切页与 POST 切页享有相同的回合级 Cedar 闭包缓存（40 次鉴权只触发 1 次 `load_closure`），
/// 且相邻两个 WS 回合各自隔离，不跨回合缓存旧实体。
#[tokio::test]
async fn ws_navigate_shares_per_turn_closure_cache_parity_with_post() {
    Box::pin(navigate_with_slot(Arc::new(ForwardSlot::new()))).await;
}

#[tokio::test]
async fn ws_navigate_with_real_command_tasks() {
    let mut running = kxed_core::testing::PluginHarness::new()
        .plugin(super::cancel::TaskScope)
        .boot()
        .await
        .unwrap();
    let tasks = running
        .require_state::<kxed_core::plugin::PluginTasks>()
        .unwrap();
    let slot = Arc::new(ForwardSlot::new());
    slot.install_commands(tasks.as_ref().clone());
    Box::pin(navigate_with_slot(slot)).await;
    running.shutdown().await.unwrap();
}

async fn navigate_with_slot(slot: Arc<ForwardSlot>) {
    const AUTHZ_CHECKS: usize = 40;
    const SIMULATED_DB_RTT: Duration = Duration::from_millis(2);
    let (store, authorizer) = setup_authorizer(SIMULATED_DB_RTT).await;

    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/start", || StartPage).unwrap();
    let authz_for_page = authorizer.clone();
    runtime
        .page("/users", move || AuthzHeavyTargetPage {
            authorizer: authz_for_page.clone(),
            checks: AUTHZ_CHECKS,
        })
        .unwrap();

    // 1. POST 路径（AuthLayer 包裹 request_cache::scope + closure_cache::scope）
    let post_page = runtime
        .mount("/start", None, Viewer::anonymous())
        .await
        .unwrap();
    store.reset();
    let post_started = Instant::now();
    let post_msg = ClientMessage {
        version: PROTOCOL_VERSION,
        page: post_page.page.clone(),
        connection: post_page.connection.clone(),
        csrf: post_page.csrf.clone(),
        guard: None,
        event_id: "nav-post".into(),
        revision: post_page.revision,
        kind: ClientKind::Navigate,
        target: "/users".into(),
        payload: serde_json::json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let post_outcome = crate::auth::request_cache::scope(
        crate::auth::engine::closure_cache::scope(runtime.handle(post_msg, &Viewer::anonymous())),
    )
    .await
    .unwrap();
    let post_elapsed = post_started.elapsed();
    let post_loads = store.calls();
    assert_ne!(post_outcome.page, post_page.page);

    // 2. WS 路径（socket::websocket -> connected_loop -> navigate）
    let ws_page = runtime
        .mount("/start", None, Viewer::anonymous())
        .await
        .unwrap();
    let (_open, stop) = watch::channel(false);
    let (socket, browser, inbound) = browser_socket(stop);
    let session = tokio::spawn(websocket(socket, runtime.clone(), slot));
    let connect = String::from_utf8(connect_message(&ws_page).to_vec()).unwrap();
    inbound.send(Message::Text(connect.into())).unwrap();
    assert_eq!(browser.frame(0).await["event_id"], "connect");

    store.reset();
    let ws_started = Instant::now();
    let ws_nav = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": ws_page.page,
        "connection": ws_page.connection,
        "csrf": ws_page.csrf,
        "event_id": "nav-ws-1",
        "revision": ws_page.revision,
        "kind": "navigate",
        "target": "/users",
        "payload": {}
    });
    inbound
        .send(Message::Text(ws_nav.to_string().into()))
        .unwrap();
    let nav_reply = browser.frame(1).await;
    let ws_elapsed = ws_started.elapsed();
    let ws_loads = store.calls();
    assert_eq!(nav_reply["event_id"], "nav-ws-1");

    eprintln!(
        "[ws-vs-post-nav] checks={AUTHZ_CHECKS} db_rtt={}ms | POST: loads={post_loads} elapsed={}ms | WS: loads={ws_loads} elapsed={}ms",
        SIMULATED_DB_RTT.as_millis(),
        post_elapsed.as_millis(),
        ws_elapsed.as_millis(),
    );

    assert_eq!(post_loads, 1, "POST turn must hit closure_cache once");
    assert_eq!(
        ws_loads, 1,
        "WS navigate turn must hit closure_cache once, matching HTTP POST"
    );

    // 3. 第二个 WS 回合必须开启全新的闭包缓存（不跨回合泄漏旧缓存）
    let next_page = nav_reply["page"].as_str().unwrap().to_owned();
    let next_conn = nav_reply["connection"].as_str().unwrap().to_owned();
    let next_csrf = nav_reply["csrf"].as_str().unwrap().to_owned();
    let next_rev = nav_reply["revision"].as_u64().unwrap();
    store.reset();
    let ws_nav_2 = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "page": next_page,
        "connection": next_conn,
        "csrf": next_csrf,
        "event_id": "nav-ws-2",
        "revision": next_rev,
        "kind": "navigate",
        "target": "/users",
        "payload": {}
    });
    inbound
        .send(Message::Text(ws_nav_2.to_string().into()))
        .unwrap();
    let nav_reply_2 = browser.frame(2).await;
    assert_eq!(nav_reply_2["event_id"], "nav-ws-2");
    assert!(nav_reply_2["page"].is_string());
    assert_ne!(nav_reply_2["page"], nav_reply["page"]);
    assert_eq!(
        store.calls(),
        1,
        "second WS turn must start with a fresh closure cache (exactly 1 load_closure)"
    );

    session.abort();
}
