use super::*;
use crate::plugin::AppState;
use crate::{AppCtx, GuardName, Identity, RequestContext};
use std::time::Duration;

struct Admins;

impl GuardAccess for Admins {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async move {
            match identity.subject() {
                "1" => Ok(Grants::new(["admin"], ["user.*", "report.view"]).unwrap()),
                "2" => Err(AccessError::Unavailable),
                "hang" => std::future::pending().await,
                _ => Ok(Grants::default()),
            }
        })
    }
}

fn admin_registry() -> GuardAccessRegistry {
    let mut registry = GuardAccessRegistry::new();
    let admin = || GuardName::new("admin").unwrap();
    assert!(registry.register(admin(), Arc::new(Admins), TIMEOUT));
    assert!(!registry.register(admin(), Arc::new(Admins), TIMEOUT));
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
    let all = Grants::new(Vec::<&str>::new(), ["*"]).unwrap();
    assert!(all.has_permission("anything.at.all"));
    assert!(!all.has_role("admin"));
}

#[test]
fn grant_names_are_bounded_and_wildcards_are_trailing_only() {
    let empty: [&str; 0] = [];
    for role in ["", "a b", "ad*", &"r".repeat(129)] {
        assert_eq!(Grants::new([role], empty), Err(GrantsError::Invalid));
    }
    for permission in ["a*", "a.*.b", "*.a", "a**", "a\tb"] {
        assert_eq!(Grants::new(empty, [permission]), Err(GrantsError::Invalid));
    }
    let many = (0..=MAX_GRANTS).map(|index| format!("p{index}"));
    assert_eq!(
        Grants::new(empty, many.map(Arc::<str>::from)),
        Err(GrantsError::TooMany)
    );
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
    let missing = ctx.grants_for("user").await.err().unwrap();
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
