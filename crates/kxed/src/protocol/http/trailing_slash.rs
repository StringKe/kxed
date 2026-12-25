//! 可选 HTTP 尾斜杠归一化层：包装在最终 HTTP `Service` 外侧（路由匹配与 `AuthLayer` 之前），显式放行 `/healthz`、`/readyz`、`/metrics`。

use axum::body::Body;
use axum::http::header::LOCATION;
use axum::http::{HeaderValue, Request, StatusCode, Uri};
use axum::response::Response;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// HTTP 请求路径尾斜杠归一化策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrailingSlashPolicy {
    /// 默认严格匹配（axum 原生行为，零重写开销）。
    #[default]
    Strict,
    /// 内部去除非根路径尾斜杠（`/users/?a=1` -> `/users?a=1`），保留方法与 body，不发重定向。
    Trim,
    /// 返回 `308 Permanent Redirect` 到无尾斜杠规范路径（保留方法、body 与 query；拒绝多前导斜杠开放重定向）。
    Redirect308,
}

/// 包装在最终 HTTP `Service` 外侧的尾斜杠归一化 Tower 层。
#[derive(Clone, Copy, Debug, Default)]
pub struct TrailingSlashLayer {
    policy: TrailingSlashPolicy,
}

impl TrailingSlashLayer {
    pub fn new(policy: TrailingSlashPolicy) -> Self {
        Self { policy }
    }
}

impl<S> Layer<S> for TrailingSlashLayer {
    type Service = TrailingSlashService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        TrailingSlashService {
            inner,
            policy: self.policy,
        }
    }
}

/// 尾斜杠归一化 Tower 服务。
#[derive(Clone)]
pub struct TrailingSlashService<S> {
    inner: S,
    policy: TrailingSlashPolicy,
}

pub enum TrailingSlashFuture<F> {
    Inner(F),
    Immediate(Option<Response>),
}

impl<S, ReqBody> Service<Request<ReqBody>> for TrailingSlashService<S>
where
    S: Service<Request<ReqBody>, Response = Response>,
    S::Future: Unpin,
{
    type Response = Response;
    type Error = S::Error;
    type Future = TrailingSlashFuture<S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request<ReqBody>) -> Self::Future {
        if self.policy == TrailingSlashPolicy::Strict {
            return TrailingSlashFuture::Inner(self.inner.call(request));
        }
        let path = request.uri().path();
        if path == "/" || is_reserved_probe(path) || !path.ends_with('/') {
            return TrailingSlashFuture::Inner(self.inner.call(request));
        }
        match self.policy {
            TrailingSlashPolicy::Strict => unreachable!(),
            TrailingSlashPolicy::Trim => {
                if let Some(rewritten) = trimmed_uri(request.uri()) {
                    *request.uri_mut() = rewritten;
                }
                TrailingSlashFuture::Inner(self.inner.call(request))
            }
            TrailingSlashPolicy::Redirect308 => {
                if let Some(location) = safe_redirect_location(request.uri()) {
                    let response = Response::builder()
                        .status(StatusCode::PERMANENT_REDIRECT)
                        .header(LOCATION, location)
                        .body(Body::empty())
                        .expect("validated redirect location header");
                    return TrailingSlashFuture::Immediate(Some(response));
                }
                TrailingSlashFuture::Inner(self.inner.call(request))
            }
        }
    }
}

impl<F, E> Future for TrailingSlashFuture<F>
where
    F: Future<Output = Result<Response, E>> + Unpin,
{
    type Output = Result<Response, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Inner(future) => Pin::new(future).poll(cx),
            Self::Immediate(response) => Poll::Ready(Ok(response
                .take()
                .expect("TrailingSlashFuture polled after completion"))),
        }
    }
}

fn is_reserved_probe(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    matches!(trimmed, "/healthz" | "/readyz" | "/metrics")
}

/// 去掉尾斜杠（保底为 `/`），保留原始 query；非法 URI 返回 `None` 交由下游正常报错。
fn trimmed_uri(uri: &Uri) -> Option<Uri> {
    let stripped = uri.path().trim_end_matches('/');
    let new_path = if stripped.is_empty() { "/" } else { stripped };
    let mut parts = uri.clone().into_parts();
    let pq = match uri.query() {
        Some(q) => format!("{new_path}?{q}"),
        None => new_path.to_owned(),
    };
    parts.path_and_query = Some(pq.parse().ok()?);
    Uri::from_parts(parts).ok()
}

/// 构造防开放重定向的相对 Location：折叠前导 `/` 与 `\`，并对非可见 ASCII 字节做百分号编码。
pub(crate) fn safe_redirect_location(uri: &Uri) -> Option<HeaderValue> {
    let stripped = uri
        .path()
        .trim_end_matches('/')
        .trim_start_matches(['/', '\\']);
    if stripped.is_empty() {
        return None;
    }
    let encoded_path = percent_encode_non_ascii(stripped);
    let target = match uri.query() {
        Some(q) => format!("/{encoded_path}?{}", percent_encode_non_ascii(q)),
        None => format!("/{encoded_path}"),
    };
    HeaderValue::from_str(&target).ok()
}

fn percent_encode_non_ascii(input: &str) -> String {
    if input.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
        return input.to_owned();
    }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 8);
    for byte in input.bytes() {
        if (0x21..=0x7E).contains(&byte) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router as AxumRouter;
    use axum::routing::{get, post};

    async fn call_once<S>(mut svc: S, req: Request<Body>) -> Response
    where
        S: Service<Request<Body>, Response = Response>,
        S::Error: std::fmt::Debug,
    {
        std::future::poll_fn(|cx| svc.poll_ready(cx)).await.unwrap();
        svc.call(req).await.unwrap()
    }

    #[tokio::test]
    async fn trim_rewrites_before_routing_and_preserves_root_query_and_probes() {
        let app = AxumRouter::new()
            .route("/", get(|| async { "root" }))
            .route("/users", get(|| async { "users" }))
            .route("/orders", post(|body: String| async move { body }))
            .route("/healthz", get(|| async { "ok" }));
        let svc = TrailingSlashLayer::new(TrailingSlashPolicy::Trim).layer(app);

        let r = call_once(
            svc.clone(),
            Request::builder()
                .uri("/users/?a=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);

        let r = call_once(
            svc.clone(),
            Request::builder()
                .method("POST")
                .uri("/orders/")
                .body(Body::from("payload"))
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);

        let r = call_once(
            svc.clone(),
            Request::builder().uri("/").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);

        // /healthz/ 不被归一化，显式放行保持原路径语义。
        let r = call_once(
            svc,
            Request::builder()
                .uri("/healthz/")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn redirect_308_preserves_query_and_blocks_open_redirect() {
        let app = AxumRouter::new().route("/users", get(|| async { "users" }));
        let svc = TrailingSlashLayer::new(TrailingSlashPolicy::Redirect308).layer(app);

        let r = call_once(
            svc,
            Request::builder()
                .uri("/users/?p=2")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(r.headers().get(LOCATION).unwrap(), "/users?p=2");

        // Property check：多前导斜杠与反斜杠伪装目标主机绝不产生协议相对 `//evil.com` 或 `/\evil.com`。
        for raw in [
            "//evil.com/",
            "///evil.com/a/",
            "////attacker.example/x/?q=1",
            "/\\evil.com/",
            "//\\\\evil.com/a/",
        ] {
            let uri: Uri = raw.parse().unwrap();
            let loc = safe_redirect_location(&uri).unwrap();
            let s = loc.to_str().unwrap();
            assert!(
                s.starts_with('/') && !s.starts_with("//") && !s.starts_with("/\\"),
                "open redirect for {raw}: {s}"
            );
        }

        // 非 ASCII 字节必须百分号编码为合法可见 ASCII（覆盖 fuzz 崩溃样本 L2FwIsWWfS8jKA==）。
        let raw_non_ascii = b"/ap\"\xc5\x96}/#(";
        let uri = Uri::try_from(&raw_non_ascii[..]).unwrap();
        let loc = safe_redirect_location(&uri).unwrap();
        let s = loc.to_str().expect("encoded location must be ASCII");
        assert!(s.starts_with('/') && !s.starts_with("//") && !s.starts_with("/\\"));
        assert!(
            s.contains("%C5%96"),
            "non-ascii must be percent-encoded: {s}"
        );
    }
}
