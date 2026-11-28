//! harness 按 facade 的方式把 WebSocket 路径挂进 graph：非升级 GET 走 `get` 降级或 426，与 HTTP 路由同路径时 graph 构造失败。
//! 升级需要 facade runtime 的连接写入面，harness 对升级请求回 501。

use crate::{RequestContext, WsGetFn, WsRoute};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

pub(super) fn mount_ws_routes(mut router: Router, routes: &[WsRoute]) -> Router {
    for route in routes {
        let fallback = route.get.clone();
        router = router.route(
            &route.path,
            get(move |request: RequestContext, headers: HeaderMap| {
                let fallback = fallback.clone();
                async move { respond(fallback, request, &headers).await }
            }),
        );
    }
    router
}

async fn respond(
    fallback: Option<WsGetFn>,
    request: RequestContext,
    headers: &HeaderMap,
) -> Response {
    let upgrade = headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    if upgrade {
        return (
            StatusCode::NOT_IMPLEMENTED,
            "WebSocket upgrade requires the kxed runtime",
        )
            .into_response();
    }
    match fallback {
        Some(get) => get(request).await,
        None => (StatusCode::UPGRADE_REQUIRED, "WebSocket upgrade required").into_response(),
    }
}
