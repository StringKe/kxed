use super::recent_auth::{boot, identity, password, recent_auth, required, WINDOW};
use crate::auth::{require_recent_auth, RECENT_AUTH_HEADER};
use axum::body::Body;
use axum::http::Request;
use axum::routing::put;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{AppErrCode, Identity, RequestContext, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

async fn call(
    state: &AppState,
    who: Option<Identity>,
    token: Option<&str>,
    session: Option<crate::session::Session>,
) -> (StatusCode, Option<String>) {
    let routes = Router::new().route(
        "/account/password",
        put(|| async { "changed" }).layer(require_recent_auth(WINDOW)),
    );
    let context = RequestContext::new("request", state.clone());
    if let Some(who) = who {
        context.set_identity(Arc::new(who)).unwrap();
    }
    let mut request = Request::put("/account/password");
    if let Some(token) = token {
        request = request.header(RECENT_AUTH_HEADER, token);
    }
    let mut request = request.body(Body::empty()).unwrap();
    request.extensions_mut().insert(context);
    if let Some(session) = session {
        request.extensions_mut().insert(session.inner().clone());
    }
    let response = routes.oneshot(request).await.unwrap();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    (response.status(), code)
}

#[tokio::test]
async fn the_layer_requires_a_confirmation_of_the_current_login() {
    let (mut manager, stored) = boot().await;
    let state = manager.app_state();
    let alice = identity("user", "7", "s1");
    let token = recent_auth(&manager)
        .confirm(&alice, password(), stored)
        .await
        .unwrap();
    assert_eq!(
        call(&state, Some(alice.clone()), Some(&token), None).await,
        (StatusCode::OK, None)
    );
    assert_eq!(call(&state, Some(alice), None, None).await, required());
    assert_eq!(
        call(
            &state,
            Some(identity("user", "8", "s9")),
            Some(&token),
            None
        )
        .await,
        required()
    );
    assert_eq!(
        call(&state, None, Some(&token), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    manager.shutdown().await.unwrap();
}

#[cfg(feature = "auth-session")]
#[tokio::test]
async fn a_form_application_keeps_the_confirmation_in_its_session() {
    use crate::auth::RECENT_AUTH_SESSION_KEY;
    use crate::session::{MemorySessionStore, Session, SessionRecords};

    let (mut manager, stored) = boot().await;
    let state = manager.app_state();
    let alice = identity("user", "7", "s1");
    let token = recent_auth(&manager)
        .confirm(&alice, password(), stored)
        .await
        .unwrap();
    let records = Arc::new(SessionRecords::new(MemorySessionStore::new(16, 16)));
    let session = Session::new(None, records, None);
    assert_eq!(
        call(&state, Some(alice.clone()), None, Some(session.clone())).await,
        required()
    );
    session
        .insert(RECENT_AUTH_SESSION_KEY, &token)
        .await
        .unwrap();
    assert_eq!(
        call(&state, Some(alice), None, Some(session.clone())).await,
        (StatusCode::OK, None)
    );
    assert_eq!(
        call(
            &state,
            Some(identity("user", "7", "s2")),
            None,
            Some(session)
        )
        .await,
        required(),
        "a later login in the same browser does not inherit it"
    );
    manager.shutdown().await.unwrap();
}
