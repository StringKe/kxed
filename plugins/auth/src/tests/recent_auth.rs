use crate::{require_recent_auth, AppCtxAuth, RecentAuth, RECENT_AUTH_HEADER};
use axum::body::Body;
use axum::http::Request;
use axum::routing::put;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::plugin::AppState;
use kxed_core::StatusCode;
use kxed_core::{AppCtx, AppErr, AppErrCode, ConfigLoader, GuardName, Identity, RequestContext};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const WINDOW: Duration = Duration::from_secs(900);

fn confirmer(key: u8) -> RecentAuth {
    RecentAuth::new(Signer::new(
        AppKey::from_bytes(&[key; MIN_APP_KEY_BYTES]).unwrap(),
    ))
}

fn identity(guard: &str, subject: &str, session: &str) -> Identity {
    Identity::new(GuardName::new(guard).unwrap(), subject, "token")
        .unwrap()
        .with_auth_session(session)
        .unwrap()
}

fn rejection(result: Result<(), AppErr>) -> (StatusCode, Option<String>) {
    let error = result.unwrap_err();
    (error.status(), error.code().map(str::to_owned))
}

fn required() -> (StatusCode, Option<String>) {
    (
        StatusCode::FORBIDDEN,
        Some("reauthentication_required".to_owned()),
    )
}

#[test]
fn a_confirmation_admits_only_its_own_login_within_the_window() {
    let auth = confirmer(1);
    let alice = identity("user", "7", "s1");
    let token = auth.confirm(&alice).unwrap();
    auth.check(&alice, Some(&token), WINDOW).unwrap();
    for other in [
        identity("user", "8", "s1"),
        identity("user", "7", "s2"),
        identity("admin", "7", "s1"),
    ] {
        assert_eq!(
            rejection(auth.check(&other, Some(&token), WINDOW)),
            required(),
            "{other:?}"
        );
    }
    assert_eq!(rejection(auth.check(&alice, None, WINDOW)), required());
    assert_eq!(
        rejection(auth.check(&alice, Some(&format!("{token}x")), WINDOW)),
        required()
    );
    assert_eq!(
        rejection(confirmer(2).check(&alice, Some(&token), WINDOW)),
        required(),
        "another app.key does not accept it"
    );
    assert_eq!(
        rejection(auth.check(&alice, Some(&token), Duration::ZERO)),
        required(),
        "a confirmation older than max_age is stale"
    );
}

fn state() -> AppState {
    let config = ConfigLoader::testing()
        .with_override("app.key", STANDARD.encode([1; MIN_APP_KEY_BYTES]))
        .unwrap()
        .load()
        .unwrap();
    AppState::with_framework_state(config).unwrap()
}

async fn call(
    state: &AppState,
    who: Option<Identity>,
    token: Option<&str>,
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
    let response = routes.oneshot(request).await.unwrap();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    (response.status(), code)
}

#[tokio::test]
async fn the_layer_requires_a_confirmation_of_the_current_login() {
    let state = state();
    let alice = identity("user", "7", "s1");
    let token = AppCtx::new(state.clone())
        .recent_auth()
        .unwrap()
        .confirm(&alice)
        .unwrap();
    assert_eq!(
        call(&state, Some(alice.clone()), Some(&token)).await,
        (StatusCode::OK, None)
    );
    assert_eq!(call(&state, Some(alice), None).await, required());
    assert_eq!(
        call(&state, Some(identity("user", "8", "s9")), Some(&token)).await,
        required()
    );
    assert_eq!(
        call(&state, None, Some(&token)).await.0,
        StatusCode::UNAUTHORIZED
    );
}
