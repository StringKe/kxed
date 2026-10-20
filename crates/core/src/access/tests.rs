use super::*;
use crate::plugin::AppState;
use crate::{AppCtx, GuardName, Identity, RequestContext};
use axum::http::StatusCode;
use std::collections::BTreeMap;
use std::time::Duration;
use tracing::field::{Field, Visit};

struct Admins;

impl GuardAccess for Admins {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        match identity.subject() {
            "1" => Ok(Grants::new(["admin"], ["user.*", "report.view"])?),
            "2" => Err(AccessError::Unavailable),
            "bad" => Ok(Grants::new(["admin"], ["posts:*"])?),
            "hang" => std::future::pending().await,
            _ => Ok(Grants::default()),
        }
    }
}

fn admin_registry() -> GuardAccessRegistry {
    let mut registry = GuardAccessRegistry::new();
    let admin = || GuardName::new("admin").unwrap();
    let shared = SharedGuardAccess::new(Arc::new(Admins));
    assert!(registry.register(admin(), shared.clone(), TIMEOUT));
    assert!(!registry.register(admin(), shared, TIMEOUT));
    registry
}

const TIMEOUT: Duration = Duration::from_secs(5);

fn identity(guard: &str, subject: &str) -> Arc<Identity> {
    let guard = GuardName::new(guard).unwrap();
    Arc::new(Identity::new(guard, subject, "test").unwrap())
}

#[test]
fn permission_wildcards_cover_only_deeper_segments() {
    let grants = Grants::new(["admin"], ["user.*", "report.view"]).unwrap();
    assert!(grants.has_role("admin"));
    assert!(!grants.has_role("Admin"));
    assert!(grants.has_permission("user.add"));
    assert!(grants.has_permission("user.profile.edit"));
    assert!(!grants.has_permission("user"));
    assert!(!grants.has_permission("user."));
    assert!(!grants.has_permission("username.add"));
    assert!(grants.has_permission("report.view"));
    assert!(!grants.has_permission("report.view.all"));
    let all = Grants::permissions_only(["*"]).unwrap();
    assert!(all.has_permission("anything.at.all"));
    assert!(!all.has_role("admin"));
}

#[test]
fn grant_names_are_bounded_and_wildcards_are_trailing_only() {
    for role in ["", "a b", "ad*", &"r".repeat(129)] {
        assert_eq!(Grants::roles_only([role]), Err(GrantsError::Invalid));
    }
    for permission in ["a*", "a.*.b", "*.a", "a**", "a\tb"] {
        assert_eq!(
            Grants::permissions_only([permission]),
            Err(GrantsError::Invalid)
        );
    }
    let many = (0..=MAX_GRANTS).map(|index| format!("p{index}"));
    assert_eq!(
        Grants::permissions_only(many.map(Arc::<str>::from)),
        Err(GrantsError::TooMany)
    );
    let staff = Grants::roles_only(["staff"]).unwrap();
    assert!(staff.has_role("staff") && staff.permissions().next().is_none());
    let duplicates = Grants::new(["a", "a"], ["x", "x"]).unwrap();
    assert_eq!(duplicates.roles().count(), 1);
    assert_eq!(duplicates.permissions().count(), 1);
}

#[tokio::test]
async fn request_checks_use_the_source_of_the_identity_guard() {
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    let status = |result: Result<(), AppErr>| result.err().map(|error| error.status());

    let context = RequestContext::new("request", state.clone());
    context.set_identity(identity("admin", "1")).unwrap();
    let ctx = AppCtx::with_request(context);
    assert_eq!(status(ctx.require_role("admin").await), None);
    assert_eq!(status(ctx.require_permission("user.delete").await), None);
    let forbidden = ctx.require_permission("billing.view").await;
    assert_eq!(status(forbidden), Some(StatusCode::FORBIDDEN));
    let missing = ctx.grants_of("user").await.err().unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let context = RequestContext::new("request", state.clone());
    context.set_identity(identity("admin", "2")).unwrap();
    let failing = AppCtx::with_request(context).require_role("admin").await;
    assert_eq!(status(failing), Some(StatusCode::SERVICE_UNAVAILABLE));

    let context = RequestContext::new("request", state);
    context.set_identity(identity("user", "1")).unwrap();
    let ctx = AppCtx::with_request(context);
    assert_eq!(ctx.grants().await.unwrap(), Grants::default());
    let other = ctx.require_role("admin").await;
    assert_eq!(status(other), Some(StatusCode::FORBIDDEN));
}

/// auth 把认证存储故障的 guard 标为不可用时，身份缺席不是未登录：读身份的授权入口回 503 而不是 401。
#[tokio::test]
async fn unavailable_identity_answers_503_instead_of_unauthorized() {
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    let admin = GuardName::new("admin").unwrap();
    let mut identities = crate::IdentitySet::new(Some(admin.clone()));
    identities.mark_unavailable(admin);
    let context = RequestContext::new("request", state);
    context.set_identities(identities).unwrap();
    let ctx = AppCtx::with_request(context);
    assert!(ctx.is_identity_unavailable());
    let role = ctx.require_role("admin").await.unwrap_err();
    assert_eq!(role.status(), StatusCode::SERVICE_UNAVAILABLE);
    let permission = ctx.require_permission("user.add").await.unwrap_err();
    assert_eq!(permission.status(), StatusCode::SERVICE_UNAVAILABLE);
    let admin = ctx.grants_of("admin").await.unwrap_err();
    assert_eq!(admin.status(), StatusCode::SERVICE_UNAVAILABLE);
    let user = ctx.grants_of("user").await.unwrap_err();
    assert_eq!(user.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(start_paused = true)]
async fn hanging_source_returns_unavailable_after_registered_timeout() {
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    let context = RequestContext::new("request", state);
    context.set_identity(identity("admin", "hang")).unwrap();
    let ctx = AppCtx::with_request(context);

    let started = tokio::time::Instant::now();
    let checked = tokio::time::timeout(TIMEOUT * 2, ctx.require_permission("user.delete"))
        .await
        .expect("AppCtx must not wait on a hanging GuardAccess");
    assert_eq!(
        checked.unwrap_err().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(started.elapsed() >= TIMEOUT);
    let role = tokio::time::timeout(TIMEOUT * 2, ctx.require_role("admin")).await;
    assert_eq!(
        role.unwrap().unwrap_err().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[derive(Clone, Default)]
struct Logs(Arc<std::sync::Mutex<Vec<BTreeMap<String, String>>>>);

struct Visitor(BTreeMap<String, String>);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl tracing::Subscriber for Logs {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_core")
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = Visitor(BTreeMap::new());
        let level = event.metadata().level().to_string();
        visitor.0.insert("level".into(), level);
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// 503 对外不带原因，只用 `require_*` 的应用要从日志看到故障 guard；故障期间日志按 guard 限频，不随请求量放大。
#[tokio::test]
async fn failing_grants_are_logged_once_per_window_with_the_guard() {
    // 只有一个 Dispatch 时 callsite interest 会被并行测试缓存成 never，多保留一个 Dispatch 让它按全部 Dispatch 计算。
    let _second = tracing::Dispatch::new(Logs::default());
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    crate::testing::pin_callsite_interest();
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    for _ in 0..3 {
        let context = RequestContext::new("request", state.clone());
        context.set_identity(identity("admin", "2")).unwrap();
        let failing = AppCtx::with_request(context).require_role("admin").await;
        assert_eq!(
            failing.unwrap_err().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    let events = logs.0.lock().unwrap().clone();
    let unavailable: Vec<_> = events
        .iter()
        .filter(|fields| fields["message"] == "authorization unavailable")
        .collect();
    let [event] = unavailable.as_slice() else {
        panic!("expected one unavailable log for three failures: {events:?}");
    };
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["guard"], "admin");
    assert_eq!(event["error"], "authorization grants are unavailable");
    assert_eq!(event["timed_out"], "false");
    assert_eq!(event["suppressed"], "0");
    assert!(!event.values().any(|value| value == "2"), "{event:?}");
}

/// 漏写 `with_access` 时角色与权限检查一律 403，每个 guard 只写一条 warn 说明它没有来源。
#[tokio::test]
async fn a_guard_without_a_source_is_denied_and_logged_once() {
    let _second = tracing::Dispatch::new(Logs::default());
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    crate::testing::pin_callsite_interest();
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    for _ in 0..3 {
        let context = RequestContext::new("request", state.clone());
        context.set_identity(identity("user", "1")).unwrap();
        let denied = AppCtx::with_request(context).require_role("admin").await;
        assert_eq!(denied.unwrap_err().status(), StatusCode::FORBIDDEN);
    }
    let events = logs.0.lock().unwrap().clone();
    let unsourced: Vec<_> = events
        .iter()
        .filter(|fields| fields["message"].contains("has no GuardAccess source"))
        .collect();
    let [event] = unsourced.as_slice() else {
        panic!("expected one log for three checks: {events:?}");
    };
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["guard"], "user");
}

/// 来源数据不合规是确定性错误：500 且不可重试，不能报成带 Retry-After 的 503 来源故障。
#[tokio::test]
async fn invalid_grants_from_the_source_are_a_settled_500() {
    let failure = admin_registry()
        .diagnose_grants(&identity("admin", "bad"))
        .await
        .unwrap_err();
    assert_eq!(
        failure.error,
        AccessError::InvalidGrants(GrantsError::Invalid)
    );
    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    let context = RequestContext::new("request", state);
    context.set_identity(identity("admin", "bad")).unwrap();
    let error = AppCtx::with_request(context)
        .require_role("admin")
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("authorization_invalid_grants"));
    assert_eq!(
        crate::CallFailure::class(&error),
        crate::FailureClass::Settled
    );
}

/// 超时与来源自己返回错误对外同为 503，日志要分得出慢依赖与故障依赖。
#[tokio::test(start_paused = true)]
async fn a_timed_out_source_is_logged_with_its_elapsed_time() {
    let _second = tracing::Dispatch::new(Logs::default());
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    crate::testing::pin_callsite_interest();
    let registry = admin_registry();
    let failure = registry
        .diagnose_grants(&identity("admin", "hang"))
        .await
        .unwrap_err();
    assert_eq!(failure.error, AccessError::Unavailable);
    assert!(failure.timed_out);
    assert!(failure.elapsed >= TIMEOUT);
    let shown = failure.to_string();
    assert!(
        shown.starts_with("authorization grants are unavailable after timing out"),
        "{shown}"
    );
    let failure = registry
        .diagnose_grants(&identity("admin", "2"))
        .await
        .unwrap_err();
    assert!(!failure.timed_out);

    let state = AppState::default();
    state.insert("test", admin_registry()).unwrap();
    let context = RequestContext::new("request", state);
    context.set_identity(identity("admin", "hang")).unwrap();
    let checked = AppCtx::with_request(context).require_role("admin").await;
    assert_eq!(
        checked.unwrap_err().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    let events = logs.0.lock().unwrap().clone();
    let event = events
        .iter()
        .find(|fields| fields["message"] == "authorization unavailable")
        .unwrap_or_else(|| panic!("missing unavailable log: {events:?}"));
    assert_eq!(event["timed_out"], "true");
    assert!(event["elapsed_ms"].starts_with('5'), "{event:?}");
}
