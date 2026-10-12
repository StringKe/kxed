//! `MethodRoute::layer` 包住这条路由的全部方法，与写在链上的位置无关；多个 `layer` 按书写顺序执行，
//! 未登记的方法仍是 405。`any` 的路由没有方法表，中间件包住整条路由。

use kxed::axum::extract::Request;
use kxed::axum::http::{HeaderMap, HeaderValue};
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::{IntoResponse, Response};
use kxed::http::{any, get, post};
use kxed::prelude::*;
use reqwest::Method;

const TRAIL: &str = "x-trail";

fn trail_of(headers: &HeaderMap) -> String {
    let seen = headers.get(TRAIL).and_then(|value| value.to_str().ok());
    seen.unwrap_or_default().to_owned()
}

/// 进入时把自己的名字接在请求头后面；handler 回显这个头，响应体就是中间件的执行顺序。
async fn mark(name: &str, mut request: Request, next: Next) -> Response {
    let trail = format!("{}{name}", trail_of(request.headers()));
    let value = HeaderValue::from_str(&trail).expect("an ASCII trail");
    request.headers_mut().insert(TRAIL, value);
    next.run(request).await
}

async fn first(request: Request, next: Next) -> Response {
    mark("a", request, next).await
}

async fn second(request: Request, next: Next) -> Response {
    mark("b", request, next).await
}

/// 拒绝一切请求：它包住哪些方法，哪些方法就是 403。
async fn deny(_: Request, _: Next) -> Response {
    StatusCode::FORBIDDEN.into_response()
}

async fn trail(headers: HeaderMap) -> String {
    trail_of(&headers)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_layer_wraps_every_method_whatever_its_place_in_the_chain() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            let marked = get(trail)
                .layer(from_fn(first))
                .post(trail)
                .layer(from_fn(second));
            router
                .route("/notes", marked)
                .route("/locked", get(trail).layer(from_fn(deny)).post(trail))
                .route("/hook", any(trail).layer(from_fn(deny)))
                .route("/split", get(trail).layer(from_fn(deny)))
                .route("/split", post(trail))
                .get("/open", trail);
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let base = format!("http://{}", running.http_addr());
    let call = |method: Method, path: &'static str| {
        let request = client.request(method, format!("{base}{path}"));
        async move {
            let response = request.send().await.expect("response");
            let status = response.status().as_u16();
            (status, response.text().await.expect("body"))
        }
    };

    // 写在第一个 layer 之后的 POST 同样经过两个中间件，顺序是书写顺序。
    let both = (200, "ab".to_owned());
    assert_eq!(call(Method::GET, "/notes").await, both);
    assert_eq!(call(Method::POST, "/notes").await, both);
    assert_eq!(call(Method::GET, "/open").await, (200, String::new()));

    // 拒绝请求的中间件包住链上的全部方法；未登记的方法不经过它，仍是 405。
    assert_eq!(call(Method::GET, "/locked").await.0, 403);
    assert_eq!(call(Method::POST, "/locked").await.0, 403);
    assert_eq!(call(Method::DELETE, "/locked").await.0, 405);
    assert_eq!(call(Method::DELETE, "/notes").await.0, 405);

    // `any` 没有方法表，每种方法都经过中间件。
    for method in [Method::GET, Method::POST, Method::DELETE] {
        assert_eq!(call(method, "/hook").await.0, 403);
    }

    // 只包一个方法时把同一路径登记成两条：中间件只在带它的那一条上。
    assert_eq!(call(Method::GET, "/split").await.0, 403);
    assert_eq!(call(Method::POST, "/split").await.0, 200);
    assert_eq!(call(Method::DELETE, "/split").await.0, 405);
    running.shutdown().await.expect("shutdown");
}
