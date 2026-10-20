use super::{AppCtx, AppCtxAccess};
use crate::access::Grants;
use crate::plugin::AppState;
use crate::{AppErr, ConfigError, ConfigLoader, ConfigSection, Identity};
use axum::http::StatusCode;
use std::sync::Arc;

struct Probe(AppCtx);

impl AsRef<AppCtx> for Probe {
    fn as_ref(&self) -> &AppCtx {
        &self.0
    }
}

struct Mailer(&'static str);

#[derive(serde::Deserialize)]
struct ProbeConfig {
    limit: usize,
}

impl ConfigSection for ProbeConfig {
    const NAMESPACE: &'static str = "access_probe";

    fn defaults() -> serde_json::Value {
        serde_json::json!({"limit": 9})
    }
}

fn probe() -> Probe {
    let state = AppState::with_framework_state(Mailer("smtp")).unwrap();
    state
        .insert("test", ConfigLoader::testing().load().unwrap())
        .unwrap();
    Probe(AppCtx::new(state))
}

#[test]
fn any_context_reads_the_same_state_and_config_as_its_app_context() {
    let ctx = probe();
    assert!(std::ptr::eq(ctx.app(), &ctx.0));
    assert_eq!(ctx.require_state::<Mailer>().unwrap().0, "smtp");
    assert!(Arc::ptr_eq(
        &ctx.state::<Mailer>().unwrap(),
        &ctx.0.state::<Mailer>().unwrap()
    ));
    assert!(ctx.state::<String>().is_none());
    assert_eq!(ctx.config::<ProbeConfig>().unwrap().limit, 9);
    assert_eq!(ctx.app().config::<ProbeConfig>().unwrap().limit, 9);
    assert_eq!(ctx.environment().unwrap(), "test");

    let missing = ctx.require_state::<String>().unwrap_err();
    assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(missing.code(), Some("state_not_registered"));
    assert_eq!(missing, ctx.0.require_state::<String>().unwrap_err());
    let class = crate::CallFailure::class(&missing);
    assert_eq!(class, crate::FailureClass::Settled);
    assert!(!crate::CallFailure::may_have_executed(&missing));
}

struct Admins;

impl crate::access::GuardAccess for Admins {
    async fn grants(&self, _: &Identity) -> Result<Grants, crate::access::AccessError> {
        Ok(Grants::new(["admin"], ["notes.*"])?)
    }
}

fn signed_in() -> Probe {
    let state = AppState::default();
    let mut registry = crate::access::GuardAccessRegistry::new();
    let guard = crate::GuardName::new("user").unwrap();
    assert!(registry.register(
        guard.clone(),
        crate::access::SharedGuardAccess::new(Admins),
        crate::testing::UNTESTED_DEADLINE
    ));
    state.insert("test", registry).unwrap();
    let request = crate::RequestContext::new("request", state);
    let identity = Identity::new(guard, "7", "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    Probe(AppCtx::with_request(request))
}

fn send<T: Send>(value: T) -> T {
    value
}

#[tokio::test]
async fn any_context_checks_roles_and_permissions_like_its_app_context() {
    let ctx = signed_in();
    assert_eq!(send(ctx.require_identity()).await.unwrap().subject(), "7");
    assert!(ctx.require_identity_of("api").await.is_err());
    send(ctx.require_role("admin")).await.unwrap();
    ctx.require_permission("notes.create").await.unwrap();
    assert!(ctx.grants().await.unwrap().has_role("admin"));
    assert!(ctx.grants_of("user").await.unwrap().has_role("admin"));
    let denied = ctx.require_role("owner").await.unwrap_err();
    assert_eq!(denied, AppErr::forbidden());
    let denied = ctx.require_permission("billing.read").await.unwrap_err();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);

    let detached = Probe(AppCtx::new(AppState::default()));
    assert_eq!(
        detached.require_role("admin").await.unwrap_err(),
        AppErr::unauthorized()
    );
    assert_eq!(
        detached.require_identity().await.unwrap_err(),
        AppErr::unauthorized()
    );
}

#[test]
fn config_without_a_repository_is_unavailable() {
    let ctx = Probe(AppCtx::new(AppState::default()));
    assert!(matches!(
        ctx.config::<ProbeConfig>(),
        Err(ConfigError::Unavailable)
    ));
    assert!(matches!(ctx.environment(), Err(ConfigError::Unavailable)));
}

/// 经 trait 默认方法与 `AppCtx` 固有方法两层转发后，日志 `at` 仍要指向业务调用行。
#[test]
fn missing_state_logs_the_business_call_site() {
    use std::sync::Mutex;
    use tracing::field::{Field, Visit};

    struct At(Arc<Mutex<Vec<String>>>);
    impl Visit for At {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "at" {
                self.0.lock().unwrap().push(format!("{value:?}"));
            }
        }
    }
    struct Capture(Arc<Mutex<Vec<String>>>);
    impl tracing::Subscriber for Capture {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::ERROR
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            event.record(&mut At(self.0.clone()));
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    let ctx = Probe(AppCtx::new(AppState::default()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let line = tracing::subscriber::with_default(Capture(seen.clone()), || {
        crate::testing::pin_callsite_interest();
        let line = line!() + 1;
        assert!(ctx.require_state::<Mailer>().is_err());
        line
    });
    let expected = format!("{}:{line}:", file!());
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|at| at.starts_with(&expected)), "{seen:?}");
}
