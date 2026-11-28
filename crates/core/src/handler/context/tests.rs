use super::*;
use crate::access::{
    AccessError, Grants, GuardAccess, GuardAccessRegistry, IdentityRevalidation, SharedGuardAccess,
};
use crate::{ConfigLoader, Identity, IdentitySet};
use axum::http::StatusCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(serde::Deserialize)]
struct ProbeConfig {
    limit: usize,
}

impl ConfigSection for ProbeConfig {
    const NAMESPACE: &'static str = "handler_probe";

    fn defaults() -> serde_json::Value {
        serde_json::json!({"limit": 7})
    }
}

#[test]
fn request_scoped_and_detached_contexts_share_one_app_state() {
    let state = AppState::default();
    state
        .insert("test", ConfigLoader::testing().load().unwrap())
        .unwrap();
    let request = RequestContext::new("request", state.clone());
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Arc::new(Identity::new(guard, "subject", "session").unwrap());
    request.set_identity(identity.clone()).unwrap();

    let scoped = AppCtx::with_request(request);
    assert!(scoped.request_context().is_some());
    assert!(Arc::ptr_eq(&scoped.identity().unwrap(), &identity));
    assert!(Arc::ptr_eq(&scoped.identity_of("user").unwrap(), &identity));
    assert_eq!(scoped.identities().unwrap().len(), 1);
    assert_eq!(scoped.config::<ProbeConfig>().unwrap().limit, 7);

    let detached = AppCtx::new(state);
    assert!(detached.request_context().is_none());
    assert!(detached.identity().is_none());
    assert_eq!(detached.config::<ProbeConfig>().unwrap().limit, 7);
}

struct Installed(u8);
#[derive(Debug)]
struct Absent;

#[test]
fn require_state_returns_the_shared_value_or_a_fixed_internal_error() {
    let state = AppState::default();
    state.insert("test", Installed(3)).unwrap();
    let ctx = AppCtx::new(state.clone());
    let installed = ctx.require_state::<Installed>().unwrap();
    assert_eq!(installed.0, 3);
    assert!(Arc::ptr_eq(&installed, &state.get::<Installed>().unwrap()));

    let error = ctx.require_state::<Absent>().unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("state_not_registered"));
    assert_eq!(error.to_string(), "internal error");
}

#[tokio::test]
async fn grants_without_an_identity_answer_coded_rejections() {
    let anonymous = AppCtx::with_request(RequestContext::new("request", AppState::default()));
    let error = anonymous.require_role("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    assert_eq!(error.status(), StatusCode::UNAUTHORIZED);

    let unavailable = AppCtx::with_request(unavailable_user());
    let error = unavailable.grants().await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    assert_eq!(error.code(), Some("authentication_unavailable"));
}

/// primary guard 的认证存储不可用、身份因此缺席的请求。
fn unavailable_user() -> RequestContext {
    let request = RequestContext::new("request", AppState::default());
    let mut identities = IdentitySet::new(Some(crate::GuardName::new("user").unwrap()));
    identities.mark_unavailable(crate::GuardName::new("user").unwrap());
    request.set_identities(identities).unwrap();
    request
}

#[tokio::test]
async fn require_identity_answers_the_same_rejections_as_grants() {
    let anonymous = AppCtx::with_request(RequestContext::new("request", AppState::default()));
    let error = anonymous.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
    assert_eq!(error, anonymous.grants().await.unwrap_err());
    let detached = AppCtx::new(AppState::default());
    let error = detached.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());

    let unavailable = AppCtx::with_request(unavailable_user());
    let error = unavailable.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error, unavailable.grants().await.unwrap_err());
    let error = unavailable.require_identity_of("user").await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
    let error = unavailable.require_identity_of("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());

    let request = RequestContext::new("request", AppState::default());
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Arc::new(Identity::new(guard, "7", "session").unwrap());
    request.set_identity(identity.clone()).unwrap();
    let signed_in = AppCtx::with_request(request);
    let required = signed_in.require_identity().await.unwrap();
    assert!(Arc::ptr_eq(&required, &identity));
    let required = signed_in.require_identity_of("user").await.unwrap();
    assert!(Arc::ptr_eq(&required, &identity));
    let error = signed_in.require_identity_of("admin").await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
}

struct Members(Arc<AtomicUsize>);

impl GuardAccess for Members {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Grants::roles_only(["member"])?)
    }
}

/// 缺省每次检查都复查并读来源；定了间隔的连接在间隔内只用本地结果，克隆出去的上下文共用同一节奏。
#[tokio::test]
async fn a_connection_revalidates_every_check_until_it_is_given_an_interval() {
    let (revalidations, sources) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let valid = Arc::new(AtomicBool::new(true));
    let guard = || crate::GuardName::new("user").unwrap();
    let state = AppState::default();
    let (calls, answer) = (revalidations.clone(), valid.clone());
    let revalidation = IdentityRevalidation::new(move |_, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        let answer = answer.load(Ordering::SeqCst);
        async move { Some(answer) }
    });
    state.insert("test", revalidation).unwrap();
    let mut registry = GuardAccessRegistry::new();
    let members = SharedGuardAccess::new(Arc::new(Members(sources.clone())));
    assert!(registry.register(guard(), members, crate::testing::UNTESTED_DEADLINE));
    state.insert("test", registry).unwrap();
    let request = RequestContext::new("request", state);
    let identity = Identity::new(guard(), "7", "token").unwrap();
    let identity = identity.with_auth_session("record-1").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    let socket = AppCtx::with_request(request).on_connection();
    let counted = || {
        (
            revalidations.load(Ordering::SeqCst),
            sources.load(Ordering::SeqCst),
        )
    };

    socket.require_role("member").await.unwrap();
    socket.require_role("member").await.unwrap();
    assert_eq!(counted(), (2, 2), "every check revalidates by default");

    socket.revalidate_every(crate::testing::UNTESTED_LEASE);
    let helper = socket.clone();
    socket.require_role("member").await.unwrap();
    helper.require_role("member").await.unwrap();
    helper.require_identity().await.unwrap();
    assert_eq!(counted(), (3, 3), "one revalidation covers the interval");

    valid.store(false, Ordering::SeqCst);
    socket.require_identity().await.unwrap();
    socket.revalidate_every(Duration::ZERO);
    let revoked = socket.require_role("member").await.unwrap_err();
    assert_eq!(revoked, AppErr::unauthorized());
    assert_eq!(counted(), (4, 3));
}

#[test]
fn a_passed_check_stays_fresh_for_the_interval_only() {
    let checks = ConnectionChecks::default();
    let start = Instant::now();
    let later = start + Duration::from_secs(1);
    checks.pass("user", start);
    assert!(
        !checks.fresh("user", start),
        "a zero interval keeps nothing"
    );

    checks.set_interval(Duration::from_secs(1));
    checks.pass("user", start);
    assert!(checks.fresh("user", start + Duration::from_millis(999)));
    assert!(!checks.fresh("user", later));
    assert!(
        !checks.fresh("admin", start),
        "each guard is checked on its own"
    );

    let grants = Grants::roles_only(["member"]).unwrap();
    checks.remember("user", start, &grants);
    assert_eq!(checks.grants("user", start), Some(grants.clone()));
    assert_eq!(checks.grants("user", later), None);
    checks.remember("user", later, &grants);
    assert_eq!(checks.grants("user", later), None, "grants follow a pass");
    checks.pass("user", later);
    assert_eq!(checks.grants("user", later), None, "a new pass reads again");
    checks.fail("user");
    assert!(!checks.fresh("user", later));
}

#[test]
fn from_extensions_reads_the_admitted_request_or_answers_503() {
    let mut extensions = axum::http::Extensions::new();
    let error = AppCtx::from_extensions(&extensions).unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error.code(), Some("request_context_unavailable"));

    extensions.insert(RequestContext::new("r-1", AppState::default()));
    let ctx = AppCtx::from_extensions(&extensions).unwrap();
    assert_eq!(ctx.request_context().unwrap().request_id(), "r-1");
}

fn named(routes: &[(&str, &str)]) -> AppCtx {
    let table: Vec<crate::command::RouteInfo> = routes
        .iter()
        .map(|(name, path)| {
            let mut info = crate::command::RouteInfo::http([], *path);
            info.name = Some((*name).to_owned());
            info
        })
        .collect();
    let state = AppState::default();
    state
        .insert("test", crate::command::RouteNames::new(&table))
        .unwrap();
    AppCtx::new(state)
}

#[test]
fn route_name_fills_and_encodes_each_parameter_as_one_segment() {
    let ctx = named(&[
        ("orders.show", "/orders/{id}"),
        ("files.show", "/t/{tenant}/files/{*path}"),
    ]);
    assert_eq!(
        ctx.route_url("orders.show", &[("id", "42")]).unwrap(),
        "/orders/42"
    );
    assert_eq!(
        ctx.route_url("orders.show", &[("id", "a?b#c %d\\e")])
            .unwrap(),
        "/orders/a%3Fb%23c%20%25d%5Ce"
    );
    assert_eq!(
        ctx.route_url("orders.show", &[("id", "订单-1.x_~")])
            .unwrap(),
        "/orders/%E8%AE%A2%E5%8D%95-1.x_~"
    );
    assert_eq!(
        ctx.route_url("files.show", &[("path", "docs/a b.pdf"), ("tenant", "t 1")])
            .unwrap(),
        "/t/t%201/files/docs/a%20b.pdf"
    );
}

/// 解码后跨段或成为 dot 段的地址会被 Auth 与 Authz 回 400，所以不生成；含点的普通值照常。
#[test]
fn route_name_refuses_a_parameter_that_would_not_stay_one_segment() {
    let ctx = named(&[("orders.show", "/orders/{id}/items")]);
    for value in ["..", ".", "a/b", "/", "../admin"] {
        let error = ctx.route_url("orders.show", &[("id", value)]).unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("http_route_not_found"), "{value:?}");
    }
    for (value, url) in [
        ("...", "/orders/.../items"),
        ("v1.2", "/orders/v1.2/items"),
        (".hidden", "/orders/.hidden/items"),
    ] {
        let path = ctx.route_url("orders.show", &[("id", value)]).unwrap();
        assert_eq!(path, url);
        assert_eq!(
            crate::request::canonical_path(&path).as_deref(),
            Some(path.as_str())
        );
    }
}

/// 通配值的空段会生成 `//evil.com/x` 这类协议相对地址，dot 段会回到上一级，都拒绝。
#[test]
fn route_name_rejects_empty_and_dot_segments_in_a_wildcard() {
    let ctx = named(&[("go", "/{*rest}"), ("files", "/files/{*path}")]);
    for (name, value) in [
        ("go", "/evil.com/x"),
        ("files", "a//b"),
        ("files", "a/"),
        ("files", "../secret"),
        ("files", "a/./b"),
    ] {
        let error = ctx.route_url(name, &[(if name == "go" { "rest" } else { "path" }, value)]);
        assert_eq!(
            error.unwrap_err().code(),
            Some("http_route_not_found"),
            "{name} {value:?}"
        );
    }
    assert_eq!(
        ctx.route_url("go", &[("rest", "evil.com/x")]).unwrap(),
        "/evil.com/x"
    );
}

#[test]
fn route_name_errors_are_500_http_route_not_found() {
    let ctx = named(&[("orders.show", "/orders/{id}")]);
    for (name, params) in [
        ("orders.missing", &[("id", "1")][..]),
        ("orders.show", &[][..]),
        ("orders.show", &[("id", "")][..]),
        ("orders.show", &[("id", "1"), ("page", "2")][..]),
    ] {
        let error = ctx.route_url(name, params).unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            error.code(),
            Some("http_route_not_found"),
            "{name} {params:?}"
        );
    }
    let bare = AppCtx::new(AppState::default());
    let error = bare.route_url("orders.show", &[("id", "1")]).unwrap_err();
    assert_eq!(error.code(), Some("http_route_not_found"));
}
