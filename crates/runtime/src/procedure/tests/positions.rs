use super::{guard, state};
use crate::procedure::{
    admit_delegated, delegate, execute, idempotency_key, mutation, CallMeta, Caller, Procedure,
};
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass, Identity, RequestContext, StatusCode};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[mutation(permission = "note.write")]
async fn keyed(ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    idempotency_key(ctx)
}

fn signed_in(subject: &str, expires_at: SystemTime) -> AppCtx {
    let request = RequestContext::new("request", state());
    let identity = Identity::new(guard(), subject, "session")
        .unwrap()
        .with_tenant("acme")
        .unwrap()
        .with_expires_at(expires_at);
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

fn later() -> SystemTime {
    SystemTime::now() + Duration::from_secs(3600)
}

#[tokio::test]
async fn the_executing_side_rebuilds_the_caller_and_reruns_the_grants() {
    let ann = signed_in("ann", later());
    let delegated = delegate(&ann).unwrap();
    let executing = AppCtx::new(ann.app_state());
    let scope = admit_delegated(&executing, keyed::descriptor(), delegated)
        .await
        .unwrap();
    let who = scope.scope.require_identity().await.unwrap();
    assert_eq!((who.subject(), who.tenant()), ("ann", Some("acme")));
    assert_eq!(who.auth_session(), None);
    let actor = scope.run(async { kxed_core::audit::current_actor() }).await;
    assert_eq!(actor.id(), Some("ann"));

    let bob = delegate(&signed_in("bob", later())).unwrap();
    let refused = admit_delegated(&executing, keyed::descriptor(), bob).await;
    assert_eq!(
        refused.err().map(|error| error.status()),
        Some(StatusCode::FORBIDDEN)
    );
}

#[tokio::test]
async fn an_authorization_past_its_deadline_is_stale_and_settled() {
    let ann = signed_in("ann", SystemTime::now() - Duration::from_secs(5));
    let delegated = delegate(&ann).unwrap();
    let error = admit_delegated(
        &AppCtx::new(ann.app_state()),
        keyed::descriptor(),
        delegated,
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(error.code(), Some("authentication_stale"));
    assert_eq!(CallFailure::class(&error), FailureClass::Settled);
}

#[tokio::test]
async fn the_idempotency_key_is_scoped_by_caller_and_tenant() {
    let ann = signed_in("ann", later());
    let caller = Caller::remote(None).with_meta(CallMeta {
        idempotency_key: Some("import-7".into()),
        ..Default::default()
    });
    let key = execute::<keyed>(&ann, caller, ()).await.unwrap();
    assert_eq!(key.as_deref(), Some("@4:acme:user:t:4:acme:3:ann:import-7"));
    let none = execute::<keyed>(&ann, Caller::remote(None), ())
        .await
        .unwrap();
    assert_eq!(none, None);
}
