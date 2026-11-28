//! `require_role` 与 `require_permission` 作为路由 layer：放行、401、403 与 handler 内判定一致，未匹配的路径不经过它。

use super::*;
use crate::plugin::AppState;
use crate::{GuardName, Identity, RequestContext};
use axum::body::Body;
use axum::http::StatusCode;
use axum::routing::get;
use tower::ServiceExt;

struct Staff;

impl GuardAccess for Staff {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        match identity.subject() {
            "admin" => Ok(Grants::new(["admin"], ["report.*"])?),
            _ => Ok(Grants::default()),
        }
    }
}

fn routes() -> axum::Router {
    axum::Router::new()
        .route("/admin/users", get(|| async { "users" }))
        .route_layer(require_role("admin"))
        .merge(
            axum::Router::new()
                .route("/reports", get(|| async { "reports" }))
                .route_layer(require_permission("report.view")),
        )
}

/// `subject` 为 `None` 时请求已准入但未登录；`admitted` 为假时连请求上下文都没有。
async fn status(path: &str, subject: Option<&str>, admitted: bool) -> StatusCode {
    let state = AppState::default();
    let mut registry = GuardAccessRegistry::new();
    let shared = SharedGuardAccess::new(Arc::new(Staff));
    let user = || GuardName::new("user").unwrap();
    assert!(registry.register(user(), shared, crate::testing::UNTESTED_DEADLINE));
    state.insert("test", registry).unwrap();
    let context = RequestContext::new("request", state);
    if let Some(subject) = subject {
        let identity = Identity::new(user(), subject, "session").unwrap();
        context.set_identity(Arc::new(identity)).unwrap();
    }
    let mut request = axum::http::Request::get(path).body(Body::empty()).unwrap();
    if admitted {
        request.extensions_mut().insert(context);
    }
    routes().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn the_layer_answers_like_the_handler_checks() {
    assert_eq!(
        status("/admin/users", Some("admin"), true).await,
        StatusCode::OK
    );
    assert_eq!(
        status("/reports", Some("admin"), true).await,
        StatusCode::OK
    );
    assert_eq!(
        status("/admin/users", Some("guest"), true).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status("/reports", Some("guest"), true).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status("/admin/users", None, true).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status("/reports", None, true).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status("/admin/users", None, false).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

/// 鉴权 layer 不把 404 改成 401：未匹配的路径不经过它。
#[tokio::test]
async fn unmatched_paths_never_reach_the_layer() {
    assert_eq!(
        status("/admin/missing", None, true).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status("/admin/missing", None, false).await,
        StatusCode::NOT_FOUND
    );
}
