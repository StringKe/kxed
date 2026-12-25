//! 测试装配：装上 `ProcedurePlugin` 的 harness、登录态注入与请求工具。

use bytes::Bytes;
use http_body_util::BodyExt;
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::http::{Body, HeaderMap, HeaderValue, Request, Router, StatusCode};
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_runtime::procedure::ProcedurePlugin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

/// 装上 `ProcedurePlugin` 的 harness；`min_api_version` 来自配置，`api_version` 是服务端世代。
pub(crate) async fn boot(api_version: u32, min_api_version: u32) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("rpc.min_api_version", min_api_version)
        .plugin(ProcedurePlugin::new().with_api_version(api_version))
        .boot_http(Router::new(), None)
        .await
        .unwrap()
}

/// 真实应用里认证层把身份写进请求上下文；这里补同一件事，`/_rpc` 才会看到登录用户。
/// 这一层套在 harness 的 request scope 外层，先建出带身份的上下文，request scope 见到已有上下文就复用。
pub(crate) fn as_user(http: Router, app: AppState, subject: &str) -> Router {
    signed_in_with(http, app, subject, "session")
}

/// Bearer 身份：scheme 不是 cookie 会话，`/_rpc` 不对它做 CSRF 判定。
pub(crate) fn as_bearer(http: Router, app: AppState, subject: &str) -> Router {
    signed_in_with(http, app, subject, "bearer")
}

fn signed_in_with(http: Router, app: AppState, subject: &str, scheme: &str) -> Router {
    let identity = Arc::new(Identity::new(guard(), subject, scheme).unwrap());
    let counter = Arc::new(AtomicU64::new(1));
    http.layer(from_fn(move |mut request: Request, next: Next| {
        let identity = identity.clone();
        let app = app.clone();
        let counter = counter.clone();
        async move {
            if request.extensions().get::<RequestContext>().is_none() {
                let id = counter.fetch_add(1, Ordering::Relaxed);
                let context = RequestContext::new(format!("rpc-{id}"), app);
                context.set_identity(identity).unwrap();
                request.extensions_mut().insert(context);
            }
            next.run(request).await
        }
    }))
}

pub(crate) fn spawn_http(
    listener: tokio::net::TcpListener,
    router: Router,
) -> tokio::task::JoinHandle<()> {
    let service = router.into_service();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let service = service.clone();
            tokio::spawn(async move {
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        io,
                        hyper::service::service_fn(move |req| {
                            let service = service.clone();
                            async move {
                                Ok::<_, std::convert::Infallible>(
                                    service.call(req.map(Body::new)).await,
                                )
                            }
                        }),
                    )
                    .await;
            });
        }
    })
}

pub(crate) async fn post(
    http: &Router,
    name: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut request =
        Request::post(format!("/_rpc/{name}")).header("content-type", "application/json");
    for (key, value) in headers {
        request = request.header(*key, HeaderValue::from_str(value).unwrap());
    }
    send(http, request.body(Body::from(body.to_owned())).unwrap()).await
}

pub(crate) async fn get(
    http: &Router,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::get(path);
    for (key, value) in headers {
        request = request.header(*key, HeaderValue::from_str(value).unwrap());
    }
    send(http, request.body(Body::empty()).unwrap()).await
}

pub(crate) async fn send(http: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let response = http.call_oneshot(request).await;
    let status = response.status();
    let headers = response.headers().clone();
    let body: Bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

/// SSE 帧名与 `data` 载荷，按出现顺序；注释与 keep-alive 行跳过。
pub(crate) fn sse_frames(body: &str) -> Vec<(String, String)> {
    body.split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .filter_map(|block| {
            let mut event = None;
            let mut data = None;
            for line in block.lines() {
                if let Some(name) = line.strip_prefix("event:") {
                    event = Some(name.strip_prefix(' ').unwrap_or(name).to_owned());
                } else if let Some(payload) = line.strip_prefix("data:") {
                    data = Some(payload.strip_prefix(' ').unwrap_or(payload).to_owned());
                }
            }
            event.map(|event| (event, data.unwrap_or_default()))
        })
        .collect()
}

pub(crate) fn body_json(response: &(StatusCode, HeaderMap, String)) -> serde_json::Value {
    serde_json::from_str(&response.2).unwrap_or(serde_json::Value::Null)
}
