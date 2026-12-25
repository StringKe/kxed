use axum::{Router, body::Body, extract::Request, http::StatusCode, middleware::Next};
use http_body_util::BodyExt;
use kxed_core::audit::Actor;
use kxed_core::auth::*;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, SecretString};
use kxed_plugins::auth::*;
use kxed_plugins::domain_events::*;
use kxed_plugins::livecell::{FlyAccountPlugin, FlySsoConfig, LivecellPlugin, Tenancy};
use kxed_plugins::rpc::mcp::*;
use kxed_runtime::{event::Event, procedure::*};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn idx(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
    fn flip(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }
    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.idx(i + 1);
            slice.swap(i, j);
        }
    }
}

#[tokio::test]
async fn auth_sync_authoritative_watermark_never_masked_by_local_writes() {
    const SEED: u64 = 0xA074_59C1_0000_0001;
    let mut rng = Rng(SEED);
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("AdminUser").with_member_of(["Role"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Doc")).unwrap();
    reg.register_action(ActionSchema {
        id: "Doc::Action::\"Read\"".into(),
        namespace: "Doc".into(),
        name: "Read".into(),
        principal_types: vec!["AdminUser".into()],
        resource_types: vec!["Doc".into()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();
    let policy = r#"permit(principal in Role::"viewer", action == Doc::Action::"Read", resource);"#;
    let actor = Actor::system();
    let viewer = EntityUid::new("Role", "viewer").unwrap();
    let doc = EntityUid::new("Doc", "d1").unwrap();
    for case in 0..128usize {
        let hub_s = Arc::new(MemoryEntityStore::new());
        let sp_s = Arc::new(MemoryEntityStore::new());
        let hub_a = Arc::new(CedarAuthorizer::build(&reg, policy, hub_s.clone()).unwrap());
        let sp_a = Arc::new(CedarAuthorizer::build(&reg, policy, sp_s.clone()).unwrap());
        let hub = AuthSyncHub::new(hub_a);
        let manifest = AppAuthzManifest {
            app_slug: format!("s-{case}"),
            build_version: "1.0.0".into(),
            schema_fragment: SchemaFragment::new(None),
            action_ids: vec!["Doc::Read".into()],
            display_name: None,
            admin_url: None,
            role_templates: Vec::new(),
        };
        let spoke = AuthSyncSpoke::new(manifest, sp_a.clone());
        let p = StoredPolicy {
            id: "p".into(),
            source: policy.into(),
            revision: 0,
            enabled: true,
        };
        let e = StoredEntity::new(viewer.clone());
        hub_s.upsert_entity(e, &actor, "i").await.unwrap();
        hub_s.put_policy(p, &actor, "i").await.unwrap();
        let (mut granted, mut last_rev) = ([false; 4], 0u64);
        for step in 0..10 {
            for k in 0..(1 + rng.idx(4)) {
                let u = EntityUid::new("AdminUser", format!("l-{step}-{k}")).unwrap();
                let r = EntityUid::new("Role", format!("lr-{k}")).unwrap();
                let edge = StoredEdge::new(u.clone(), r.clone(), &actor, "l");
                sp_s.grant_edge(edge, &actor, "l").await.unwrap();
                if rng.flip() {
                    sp_s.revoke_edge(&u, &r, &actor, "l").await.unwrap();
                }
            }
            let idx = rng.idx(4);
            let u = EntityUid::new("AdminUser", format!("u-{idx}")).unwrap();
            if rng.flip() {
                let edge = StoredEdge::new(u, viewer.clone(), &actor, "h");
                hub_s.grant_edge(edge, &actor, "h").await.unwrap();
                granted[idx] = true;
            } else {
                hub_s.revoke_edge(&u, &viewer, &actor, "h").await.unwrap();
                granted[idx] = false;
            }
            let delta = hub.export_delta(last_rev).await.unwrap();
            let prev = sp_s.authoritative_revision().await.unwrap();
            spoke.apply_delta(&delta).await.unwrap();
            let next = sp_s.authoritative_revision().await.unwrap();
            assert!(
                next >= prev && next == delta.revision,
                "seed={SEED:#x} case={case}"
            );
            last_rev = next;
            if rng.flip() {
                let stale = hub.export_delta(0).await.unwrap();
                spoke.apply_delta(&stale).await.unwrap();
                assert_eq!(sp_s.authoritative_revision().await.unwrap(), last_rev);
            }
            for (i, &allow) in granted.iter().enumerate() {
                let uid = EntityUid::new("AdminUser", format!("u-{i}")).unwrap();
                let req = AuthzRequest::new(uid, "Doc::Action::\"Read\"")
                    .with_resource(doc.clone(), BTreeMap::new());
                assert_eq!(sp_a.inspect(&req).await.unwrap().is_allowed(), allow);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PropOrderEvent {
    order_id: String,
    version: i64,
}
impl Event for PropOrderEvent {
    const NAME: &'static str = "prop.order.updated";
}

fn order_env(id: &str, group: Option<&str>, ord: &str, ver: i64) -> DomainEventEnvelope {
    DomainEventEnvelope {
        event_id: id.into(),
        source_service: "orders-svc".into(),
        event_name: PropOrderEvent::NAME.into(),
        schema_version: 1,
        idempotency_key: id.into(),
        partition_key: ord.into(),
        entity_key: Some(format!("Order:{ord}")),
        payload_json: json!({"order_id": ord, "version": ver}).to_string(),
        occurred_at_ms: 1_700_000_000_000,
        source_updated_at_ms: ver * 1000,
        target_consumer_group: group.map(str::to_owned),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn domain_events_explicit_target_group_and_out_of_order_version_convergence() {
    const SEED: u64 = 0xD0A1_E001_0000_0002;
    let mut rng = Rng(SEED);
    for case in 0..128usize {
        let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
        let applied = Arc::new(Mutex::new(Vec::<i64>::new()));
        let applied_ref = Arc::clone(&applied);
        let mut subs = SubscriptionRegistry::new();
        subs.subscribe_versioned::<PropOrderEvent, _, _, _>(
            "group-active",
            |e, _| {
                Some(VersionedKey {
                    entity_key: format!("Order:{}", e.order_id),
                    schema_version: 1,
                    source_updated_at_ms: e.version * 1000,
                    force_override: false,
                })
            },
            move |e, _| {
                let a = Arc::clone(&applied_ref);
                async move {
                    a.lock().push(e.version);
                    Ok(())
                }
            },
        );
        let dispatcher = DomainEventDispatcher::new(Arc::clone(&store), Arc::new(subs));
        let (mg, mid, ord) = (
            format!("missing-{}", rng.idx(1000)),
            format!("em-{case}"),
            format!("ord-{case}"),
        );
        let err = dispatcher
            .dispatch(order_env(&mid, Some(&mg), &ord, 1))
            .await
            .unwrap_err();
        assert!(
            matches!(err, DomainEventError::ConsumerGroupNotFound { ref consumer_group, .. } if consumer_group == &mg),
            "seed={SEED:#x} case={case} err={err:?}"
        );
        assert!(
            !store
                .has_inbox_event(&mg, "orders-svc", &mid)
                .await
                .unwrap()
        );

        let count = 3 + rng.idx(7);
        let mut evts: Vec<(String, i64)> = (1..=count as i64)
            .map(|v| (format!("e-{case}-v{v}"), v))
            .collect();
        evts.push(evts[rng.idx(evts.len())].clone());
        rng.shuffle(&mut evts);
        let (mut max_v, mut seen) = (0i64, BTreeSet::new());
        for (eid, ver) in evts {
            let out = dispatcher
                .dispatch(order_env(&eid, Some("group-active"), &ord, ver))
                .await
                .unwrap();
            let exp = if !seen.insert(eid) {
                InboxOutcome::DuplicateSkipped
            } else if ver <= max_v {
                InboxOutcome::StaleIgnored
            } else {
                max_v = ver;
                InboxOutcome::Processed
            };
            assert_eq!(out, vec![exp], "seed={SEED:#x} case={case}");
        }
        assert_eq!(applied.lock().last().copied(), Some(count as i64));
    }
}

#[tokio::test]
async fn stateless_identity_revalidation_expiry_revocation_and_stateful_fail_closed() {
    const SEED: u64 = 0x57A7_E1E5_0000_0003;
    let mut rng = Rng(SEED);
    let revoked = Arc::new(Mutex::new(BTreeSet::<String>::new()));
    let revoked_ref = Arc::clone(&revoked);
    let key =
        "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZg==";
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_key(SecretString::from(key.to_owned()))
        .with_login_url("https://hub.example.com/login")
        .with_allowed_redirect_hosts(["spoke.example.com"])
        .with_revocation_check(move |c| {
            let (set, uid) = (Arc::clone(&revoked_ref), c.user_id.clone());
            async move { set.lock().contains(&uid) }
        });
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_entity_store(Arc::new(MemoryEntityStore::new()));
    let mut running = PluginHarness::new()
        .config_override("app.slug", "prop_reval")
        .config_override("app.key", key)
        .config_override("session.cookie.secure", false)
        .plugin(LivecellPlugin::new())
        .plugin(fly)
        .boot()
        .await
        .unwrap();

    let reval = running.state::<IdentityRevalidation>().expect("reval");
    let (guard, remote) = (
        GuardName::new("user").unwrap(),
        GuardName::new("remote_only").unwrap(),
    );
    let now = SystemTime::now();

    for case in 0..256usize {
        let sub = format!("u-{case}");
        let is_revoked = rng.flip();
        let init = if rng.flip() {
            Initiator::Client
        } else {
            Initiator::Server
        };
        if is_revoked {
            revoked.lock().insert(sub.clone());
        } else {
            revoked.lock().remove(&sub);
        }
        if rng.flip() {
            let id = Identity::new(remote.clone(), sub, "session")
                .unwrap()
                .with_auth_session(format!("sess-{case}"))
                .unwrap();
            assert_eq!(reval.still_valid(Arc::new(id), init).await, None);
            continue;
        }
        let base = Identity::new(guard.clone(), sub, "sso").unwrap();
        let (id, expired) = match rng.idx(3) {
            0 => (base, false),
            1 => {
                let ts = now + Duration::from_secs(10 + rng.next_u64() % 3600);
                (base.with_expires_at(ts), false)
            }
            _ => {
                let ts = now - Duration::from_secs(5 + rng.next_u64() % 3600);
                (base.with_expires_at(ts), true)
            }
        };
        let verdict = reval.still_valid(Arc::new(id), init).await;
        assert!(verdict.is_some(), "seed={SEED:#x} case={case}");
        assert_eq!(verdict, Some(!expired && !is_revoked));
    }
    running.shutdown().await.unwrap();
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
struct QIn {}
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
struct QOut {
    ok: bool,
}
#[derive(Clone, Copy)]
struct PropQuery;

impl Procedure for PropQuery {
    type Input = QIn;
    type Output = QOut;
    fn descriptor() -> &'static ProcedureDescriptor {
        static DESC: ProcedureDescriptor = ProcedureDescriptor {
            name: "prop_restricted_query",
            kind: ProcedureKind::Query,
            http: None,
            stream: false,
            bind: false,
            internal: true,
            public: false,
            position: Position::Local,
            description: "Property test query",
            source: "tests",
            input: kxed_runtime::procedure::schema_of::<QIn>,
            output: kxed_runtime::procedure::schema_of::<QOut>,
            fields: None,
            access: Access::NONE,
            layers: &[],
            idempotent: true,
            recent_auth: None,
            errors: &[],
            delivery: Delivery::Ordered,
            event: None,
            snapshot: None,
            governance: ProcedureGovernance::DEFAULT,
        };
        &DESC
    }
    fn invoke(_: &AppCtx, _: QIn, _: Checks) -> __BoxFuture<'_, Result<QOut, AppErr>> {
        Box::pin(async { Ok(QOut { ok: true }) })
    }
}

struct DynAuth(Arc<Mutex<Vec<String>>>);
impl RestrictedMcpAuthenticator for DynAuth {
    fn authenticate<'a>(
        &'a self,
        _: &'a AppCtx,
        _: &'a str,
        _: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>> {
        let scopes = self.0.lock().clone();
        Box::pin(async move {
            let p = PrincipalUid::new("Hub::Employee", "emp-prop").unwrap();
            let id = scopes
                .into_iter()
                .fold(RestrictedMcpIdentity::new(p, "c"), |acc, s| {
                    acc.with_scope(s)
                });
            Ok(id)
        })
    }
}

struct FixedAuthz(bool);
impl Authorizer for FixedAuthz {
    fn inspect<'a>(
        &'a self,
        _: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let ok = self.0;
        Box::pin(async move {
            if ok {
                Ok(AuthzDecision::allow(vec!["permit".into()], 0))
            } else {
                Err(AuthzError::Unavailable("cedar offline".into()))
            }
        })
    }
    fn plan_filter<'a>(
        &'a self,
        _: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

async fn post_mcp(router: &Router, payload: &Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", "Bearer pat-prop")
        .body(Body::from(serde_json::to_vec(payload).unwrap()))
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let st = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn boot_mcp(
    scopes: Arc<Mutex<Vec<String>>>,
    authz: Option<Arc<dyn Authorizer>>,
) -> (RunningPluginHarness, Router) {
    let plugin = McpPlugin::restricted(DynAuth(scopes))
        .with_query::<PropQuery>("hub:mcp.read", "Hub::Action::\"Read\"");
    let mut h = PluginHarness::new().plugin(plugin);
    if let Some(a) = authz {
        h = h.state(a);
    }
    let running = h.boot_http(Router::new(), None).await.unwrap();
    let app = running.app_state();
    let router = running.http().unwrap().layer(axum::middleware::from_fn(
        move |mut req: Request, next: Next| {
            let app = app.clone();
            async move {
                req.extensions_mut()
                    .insert(RequestContext::new("req-mcp", app));
                next.run(req).await
            }
        },
    ));
    (running, router)
}

#[tokio::test]
async fn restricted_mcp_exact_product_scope_and_missing_or_unavailable_authorizer() {
    const SEED: u64 = 0xAC10_C0DE_0000_0004;
    let mut rng = Rng(SEED);
    let pool = [
        "hub:mcp.read",
        "*",
        "HUB:MCP.READ",
        "Hub:Mcp.Read",
        "hub:mcp.read ",
        " hub:mcp.read",
        "hub:mcp.*",
        "hub:*",
        "mcp:read",
        "legacy:hub:read",
        "hub:mcp.write",
        "",
    ];
    let active = Arc::new(Mutex::new(Vec::<String>::new()));
    let (mut running, router) = boot_mcp(active.clone(), Some(Arc::new(FixedAuthz(true)))).await;
    let list_req = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let call_req = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"prop_restricted_query","arguments":{}}});

    for case in 0..128usize {
        let len = rng.idx(5);
        let chosen: Vec<String> = (0..len).map(|_| pool[rng.idx(pool.len())].into()).collect();
        let exact = chosen.iter().any(|s| s == "hub:mcp.read");
        *active.lock() = chosen.clone();
        let (st, lb) = post_mcp(&router, &list_req).await;
        assert_eq!(st, StatusCode::OK, "seed={SEED:#x} case={case}");
        assert_eq!(
            lb["result"]["tools"].as_array().unwrap().len(),
            usize::from(exact)
        );
        let (cst, cb) = post_mcp(&router, &call_req).await;
        assert_eq!(cst, StatusCode::OK);
        let err = cb["result"]["isError"].as_bool().unwrap_or(false) || cb.get("error").is_some();
        assert_eq!(!err, exact, "seed={SEED:#x} case={case} {chosen:?}");
    }
    running.shutdown().await.unwrap();

    let exact = Arc::new(Mutex::new(vec!["hub:mcp.read".into()]));
    for authz in [
        None,
        Some(Arc::new(FixedAuthz(false)) as Arc<dyn Authorizer>),
    ] {
        let (mut r, http) = boot_mcp(exact.clone(), authz).await;
        let (st, body) = post_mcp(&http, &list_req).await;
        assert!(
            st != StatusCode::OK || body.get("error").is_some(),
            "st={st} body={body}"
        );
        r.shutdown().await.unwrap();
    }
}
