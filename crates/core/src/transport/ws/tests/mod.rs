use super::*;
use crate::AppCtxAccess as _;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicBool, Ordering};

mod pump;

#[derive(Default)]
struct RecordingSink {
    request: Option<RequestContext>,
    terminated: AtomicBool,
}

impl ConnectionSink for RecordingSink {
    fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text(&self, _: Utf8Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text_wait(&self, _: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async { Ok(()) })
    }

    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }

    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }

    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }

    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }

    fn close(&self) -> Result<(), Reject> {
        self.terminate();
        Ok(())
    }

    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
    }

    fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

fn upgraded_with(identities: Option<crate::IdentitySet>) -> Ws {
    upgraded_in(AppState::default(), identities)
}

fn upgraded_in(state: AppState, identities: Option<crate::IdentitySet>) -> Ws {
    let context = RequestContext::new("upgrade", state);
    if let Some(identities) = identities {
        context.set_identities(identities).unwrap();
    }
    let sink = RecordingSink {
        request: Some(context),
        ..RecordingSink::default()
    };
    let events = Vec::<Result<Message, axum::Error>>::new();
    let stream = futures_util::stream::iter(events);
    Ws::with_read_pump(stream, Arc::new(sink), watch::channel(false).1, None).0
}

#[tokio::test]
async fn require_identity_on_a_socket_answers_like_the_http_context() {
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Identity::new(guard.clone(), "alice", "session").unwrap();
    let signed_in = upgraded_with(Some(crate::IdentitySet::single(Arc::new(identity))));
    assert_eq!(
        signed_in.require_identity().await.unwrap().subject(),
        "alice"
    );
    let anonymous = upgraded_with(None).require_identity().await.unwrap_err();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let mut outage = crate::IdentitySet::new(Some(guard.clone()));
    outage.mark_unavailable(guard);
    let unavailable = upgraded_with(Some(outage));
    assert!(unavailable.is_identity_unavailable());
    let error = unavailable.require_identity().await.unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn checks_on_a_socket_see_a_session_revoked_after_the_upgrade() {
    use crate::access::IdentityRevalidation;
    let valid = Arc::new(std::sync::Mutex::new(Some(true)));
    let state = AppState::default();
    let answer = valid.clone();
    state
        .insert(
            "test",
            IdentityRevalidation::new(move |_, _| {
                let answer = *answer.lock().unwrap();
                async move { answer }
            }),
        )
        .unwrap();
    let guard = crate::GuardName::new("user").unwrap();
    let session = Identity::new(guard.clone(), "alice", "token")
        .unwrap()
        .with_auth_session("s1")
        .unwrap();
    let socket = upgraded_in(
        state.clone(),
        Some(crate::IdentitySet::single(Arc::new(session))),
    );
    assert_eq!(socket.require_identity().await.unwrap().subject(), "alice");
    assert_eq!(
        socket.grants().await.unwrap(),
        crate::access::Grants::default()
    );

    *valid.lock().unwrap() = Some(false);
    assert_eq!(
        socket.require_role("admin").await.unwrap_err(),
        AppErr::unauthorized()
    );
    assert_eq!(
        socket.require_identity().await.unwrap_err(),
        AppErr::unauthorized()
    );
    let helper = socket.app().require_identity().await.unwrap_err();
    assert_eq!(helper, AppErr::unauthorized());
    *valid.lock().unwrap() = None;
    let unavailable = socket.require_permission("report.view").await.unwrap_err();
    assert_eq!(unavailable, AppErr::authentication_unavailable());

    let expired = Identity::new(guard, "bob", "bearer")
        .unwrap()
        .with_expires_at(std::time::SystemTime::UNIX_EPOCH);
    let socket = upgraded_in(state, Some(crate::IdentitySet::single(Arc::new(expired))));
    assert_eq!(
        socket.require_role("admin").await.unwrap_err(),
        AppErr::unauthorized()
    );
    let error = socket.app().require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::unauthorized());
}

#[tokio::test]
async fn a_session_identity_without_a_revalidation_source_is_unavailable() {
    let guard = crate::GuardName::new("user").unwrap();
    let session = Identity::new(guard, "alice", "token")
        .unwrap()
        .with_auth_session("s1")
        .unwrap();
    let socket = upgraded_with(Some(crate::IdentitySet::single(Arc::new(session))));
    let error = socket.require_identity().await.unwrap_err();
    assert_eq!(error, AppErr::authentication_unavailable());
}
