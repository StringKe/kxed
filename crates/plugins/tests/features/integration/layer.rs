//! `require_feature`：登录请求按 `<guard>:<subject>` 判定，匿名请求只看全局覆盖与 `all`、`none`，关闭时 404 `feature_denied`，认证存储不可用时 503，没有注册 plugin 时 500。

use crate::support::{serving, sqlite};
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{AppErrCode, GuardName, Identity, IdentitySet, RequestContext, StatusCode};
use kxed_plugins::settings::{require_feature, Features};
use std::sync::Arc;
use tower::ServiceExt;

enum Who {
    Anonymous,
    User(&'static str),
    Unavailable,
}

async fn call(state: &AppState, feature: &'static str, who: Who) -> (StatusCode, Option<String>) {
    let routes = Router::new().route(
        "/gated",
        get(|| async { "ok" }).layer(require_feature(feature)),
    );
    let context = RequestContext::new("request", state.clone());
    let guard = GuardName::new("user").unwrap();
    match who {
        Who::Anonymous => {}
        Who::User(subject) => {
            let identity = Identity::new(guard, subject, "token").unwrap();
            context.set_identity(Arc::new(identity)).unwrap();
        }
        Who::Unavailable => {
            let mut identities = IdentitySet::new(Some(guard.clone()));
            identities.mark_unavailable(guard);
            context.set_identities(identities).unwrap();
        }
    }
    let mut request = Request::get("/gated").body(Body::empty()).unwrap();
    request.extensions_mut().insert(context);
    let response = routes.oneshot(request).await.unwrap();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    (response.status(), code)
}

fn denied() -> (StatusCode, Option<String>) {
    (StatusCode::NOT_FOUND, Some("feature_denied".to_owned()))
}

const OPEN: (StatusCode, Option<String>) = (StatusCode::OK, None);

#[tokio::test]
async fn the_layer_admits_by_the_identity_scope_and_hides_closed_routes() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let state = running.app_state();
    let features = running.require_state::<Features>().unwrap();

    assert_eq!(call(&state, "launched", Who::Anonymous).await, OPEN);
    assert_eq!(call(&state, "dark", Who::User("7")).await, denied());
    features.enable("dark", Some("user:7")).await.unwrap();
    assert_eq!(
        call(&state, "dark", Who::User("7")).await,
        OPEN,
        "the scope is <guard>:<subject>"
    );
    assert_eq!(call(&state, "dark", Who::User("8")).await, denied());
    assert_eq!(call(&state, "dark", Who::Anonymous).await, denied());

    assert_eq!(
        call(&state, "beta", Who::Anonymous).await,
        denied(),
        "a percentage never admits anonymous requests"
    );
    features.enable("beta", None).await.unwrap();
    assert_eq!(
        call(&state, "beta", Who::Anonymous).await,
        OPEN,
        "a global override covers anonymous requests"
    );

    let (status, _) = call(&state, "launched", Who::Unavailable).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, code) = call(&state, "nope", Who::Anonymous).await;
    assert_eq!(
        (status, code.as_deref()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("feature_not_registered")
        )
    );
    drop(features);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_layer_without_the_plugin_is_a_wiring_error() {
    let (status, code) = call(&AppState::default(), "launched", Who::Anonymous).await;
    assert_eq!(
        (status, code.as_deref()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("state_not_registered")
        )
    );
}

#[tokio::test]
async fn full_width_321_byte_user_scope_round_trips_through_store_and_layer() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let state = running.app_state();
    let features = running.require_state::<Features>().unwrap();

    let max_scope = format!("{}:{}", "g".repeat(64), "u".repeat(256));
    assert_eq!(max_scope.len(), kxed_plugins::settings::MAX_SCOPE_BYTES);
    features.enable("dark", Some(&max_scope)).await.unwrap();
    assert!(features.is_active("dark", &max_scope).await.unwrap());
    assert!(features.reset("dark", Some(&max_scope)).await.unwrap());
    assert!(!features.is_active("dark", &max_scope).await.unwrap());

    let guard_str = "g".repeat(kxed_core::MAX_GUARD_NAME_BYTES);
    let subject_str = "u".repeat(256);
    let identity_scope = format!("{guard_str}:{subject_str}");
    assert!(identity_scope.len() > 255);
    features
        .enable("dark", Some(&identity_scope))
        .await
        .unwrap();

    let routes = Router::new().route(
        "/gated",
        get(|| async { "ok" }).layer(require_feature("dark")),
    );
    let context = RequestContext::new("request", state.clone());
    let identity = Identity::new(
        GuardName::new(guard_str.as_str()).unwrap(),
        subject_str.as_str(),
        "token",
    )
    .unwrap();
    context.set_identity(Arc::new(identity)).unwrap();
    let mut request = Request::get("/gated").body(Body::empty()).unwrap();
    request.extensions_mut().insert(context);
    let response = routes.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    assert!(features.reset("dark", Some(&identity_scope)).await.unwrap());
    drop(features);
    running.shutdown().await.unwrap();
}
