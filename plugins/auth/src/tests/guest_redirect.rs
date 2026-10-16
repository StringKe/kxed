use crate::redirect_guests_to;
use axum::body::Body;
use axum::http::header::{ACCEPT, LOCATION};
use axum::http::{Method, Request};
use axum::routing::any;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{AppErrCode, GuardName, Identity, IdentitySet, RequestContext, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

enum Who {
    Guest,
    Signed,
    Unavailable,
}

/// 返回状态码、`Location` 与错误码。
async fn call(
    method: Method,
    uri: &str,
    accept: Option<&str>,
    who: Who,
) -> (StatusCode, Option<String>, Option<String>) {
    let routes = Router::new()
        .route("/dashboard", any(|| async { "dashboard" }))
        .layer(redirect_guests_to("/login"));
    let context = RequestContext::new("request", AppState::default());
    let guard = GuardName::new("user").unwrap();
    match who {
        Who::Guest => {}
        Who::Signed => {
            let identity = Identity::new(guard, "7", "session").unwrap();
            context.set_identity(Arc::new(identity)).unwrap();
        }
        Who::Unavailable => {
            let mut identities = IdentitySet::new(Some(guard.clone()));
            identities.mark_unavailable(guard);
            context.set_identities(identities).unwrap();
        }
    }
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(accept) = accept {
        request = request.header(ACCEPT, accept);
    }
    let mut request = request.body(Body::empty()).unwrap();
    request.extensions_mut().insert(context);
    let response = routes.oneshot(request).await.unwrap();
    let location = response
        .headers()
        .get(LOCATION)
        .map(|value| value.to_str().unwrap().to_owned());
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    (response.status(), location, code)
}

#[tokio::test]
async fn a_browser_guest_is_sent_to_the_login_page_with_the_original_address() {
    assert_eq!(
        call(
            Method::GET,
            "/dashboard?tab=orders&page=2",
            Some(BROWSER),
            Who::Guest
        )
        .await,
        (
            StatusCode::FOUND,
            Some("/login?next=%2Fdashboard%3Ftab%3Dorders%26page%3D2".to_owned()),
            None
        )
    );
    assert_eq!(
        call(Method::POST, "/dashboard", Some(BROWSER), Who::Guest).await,
        (StatusCode::FOUND, Some("/login".to_owned()), None),
        "a form post is not replayed after login"
    );
}

#[tokio::test]
async fn json_and_unlabelled_requests_keep_the_401() {
    for accept in [Some("application/json"), Some("*/*"), None] {
        assert_eq!(
            call(Method::GET, "/dashboard", accept, Who::Guest).await,
            (
                StatusCode::UNAUTHORIZED,
                None,
                Some("unauthorized".to_owned())
            ),
            "{accept:?}"
        );
    }
}

#[tokio::test]
async fn a_signed_in_request_passes_and_an_unavailable_store_is_not_a_redirect() {
    assert_eq!(
        call(Method::GET, "/dashboard", Some(BROWSER), Who::Signed).await,
        (StatusCode::OK, None, None)
    );
    let (status, location, code) =
        call(Method::GET, "/dashboard", Some(BROWSER), Who::Unavailable).await;
    assert_eq!((status, location), (StatusCode::SERVICE_UNAVAILABLE, None));
    assert_eq!(code.as_deref(), Some("authentication_unavailable"));
}
