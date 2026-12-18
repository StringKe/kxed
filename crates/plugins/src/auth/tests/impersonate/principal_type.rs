use super::Stamps;
use crate::auth::{AuthPlugin, AuthSessions, LoginOptions, MemoryAuthStore};
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use kxed_core::audit::within_request;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, EntityUid,
    FilterPlan, FilterRequest, PrincipalUid,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, RequestContext};
use std::sync::{Arc, Mutex};

type RecordedRequests = Arc<Mutex<Vec<(PrincipalUid, Option<EntityUid>)>>>;

#[derive(Clone, Default)]
struct RecordingAuthorizer {
    seen: RecordedRequests,
    kind: String,
}

impl Authorizer for RecordingAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        if request.action == "Auth::Action::\"Impersonate\"" {
            self.seen
                .lock()
                .unwrap()
                .push((request.principal.clone(), request.resource.clone()));
        }
        let allowed = request.action == "Auth::Action::\"Impersonate\""
            && request.principal.entity_type() == self.kind
            && request
                .resource
                .as_ref()
                .is_some_and(|r| r.entity_type() == self.kind);
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["employee-impersonate".to_owned()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

#[tokio::test]
async fn impersonate_uses_configured_auth_principal_type_for_actor_and_target() {
    check_principals("Employee", "root", "alice").await;
    let mut rng = crate::proptest_support::Rng::new(0x3728_6d47);
    for _ in 0..16 {
        let kind = format!("Actor_{}", rng.ident(1, 18).replace('-', "_"));
        let actor = format!("from_{}", rng.ident(1, 20));
        let target = format!("to_{}", rng.ident(1, 20));
        check_principals(&kind, &actor, &target).await;
    }
}

async fn check_principals(kind: &str, actor: &str, target: &str) {
    let stamps = Arc::new(Stamps::default());
    let cookies = MemorySessionStore::new(64, 64);
    let store = MemoryAuthStore::new(64).unwrap();
    let authorizer = RecordingAuthorizer {
        kind: kind.to_owned(),
        ..Default::default()
    };
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .config_override("auth.principal_type", kind)
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(store, stamps.clone())
                .with_sessions()
                .with_authorizer(Arc::new(authorizer.clone())),
        )
        .boot()
        .await
        .unwrap();

    let auth = running.state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(cookies));
    let session = Session::new(None, records.clone(), None);
    auth.login(&session, stamps.principal(actor), LoginOptions::default())
        .await
        .unwrap();
    let session = Session::new(session.id(), records.clone(), None);

    let identity = auth.authenticate_session(&session).await.unwrap().unwrap();
    let request = RequestContext::new("request", running.app_state());
    request.set_identity(Arc::new(identity)).unwrap();
    let ctx = AppCtx::with_request(request.clone());
    within_request(
        request,
        auth.impersonate(&ctx, &session, stamps.principal(target)),
    )
    .await
    .unwrap();

    let recorded = authorizer.seen.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, PrincipalUid::new(kind, actor).unwrap());
    assert_eq!(recorded[0].1, Some(EntityUid::new(kind, target).unwrap()));
    running.shutdown().await.unwrap();
}
