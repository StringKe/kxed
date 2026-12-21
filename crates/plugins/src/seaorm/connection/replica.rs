//! `database.read_connection` 的请求内 sticky：一个 HTTP 请求取过主库之后，同一请求里的 `ctx.read_db()` 也回到主库，刚写入的行不会因副本延迟读不到。标记放在每个请求自己的 task-local 里，不跨请求，也不跟着 `tokio::spawn` 走。

use crate::seaorm::DatabaseConfig;
use axum::extract::Request;
use axum::middleware::{from_fn, Next};
use axum::response::Response;
use kxed_core::plugin::{PluginResult, PluginRun};
use std::cell::Cell;

tokio::task_local! {
    static PRIMARY_USED: Cell<bool>;
}

/// `ctx.db()` 调用时记一次；不在请求作用域里（Task、命令、WebSocket 连接任务）时没有可记的地方。
pub(crate) fn mark_primary_used() {
    let _ = PRIMARY_USED.try_with(|used| used.set(true));
}

pub(crate) fn primary_used() -> bool {
    PRIMARY_USED.try_with(Cell::get).unwrap_or(false)
}

/// 只在配了读连接时给业务路由加作用域层，没配时 `read_db` 本来就是主库。
/// 独立分支暂挂 `http_request_hook` 最外侧，待合流 `HttpStage::RequestScope` 后切为 `ctx.http_transform(HttpStage::RequestScope, ...)` 以覆盖 `Session`/`Authentication` 写库。
pub(crate) fn install(ctx: &PluginRun, config: &DatabaseConfig) -> PluginResult {
    if config.read_connection.is_none() {
        return Ok(());
    }
    ctx.http_request_hook(|graphs| graphs.layer_all(from_fn(scoped)))
}

async fn scoped(request: Request, next: Next) -> Response {
    PRIMARY_USED
        .scope(Cell::new(false), next.run(request))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    #[tokio::test]
    async fn sticky_scope_covers_session_and_auth_writes_when_wrapped_outside() {
        // 模拟 Session/Auth 中间件在写主库时调用 mark_primary_used，业务 handler 内应观测到 primary_used() == true。
        let auth_write_layer = from_fn(|req: Request, next: Next| async move {
            if req.uri().path() == "/login-write" {
                mark_primary_used();
            }
            next.run(req).await
        });

        let app = Router::new()
            .route(
                "/login-write",
                get(|| async {
                    if primary_used() {
                        "primary"
                    } else {
                        "replica"
                    }
                }),
            )
            .route(
                "/readonly",
                get(|| async {
                    if primary_used() {
                        "primary"
                    } else {
                        "replica"
                    }
                }),
            )
            .layer(auth_write_layer)
            .layer(from_fn(scoped));

        let res_write = app
            .clone()
            .oneshot(Request::get("/login-write").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res_write.status(), StatusCode::OK);
        let body = res_write.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), b"primary");

        let res_read = app
            .oneshot(Request::get("/readonly").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res_read.status(), StatusCode::OK);
        let body = res_read.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), b"replica");
    }
}
