use futures_util::future::BoxFuture;
use http_body_util::BodyExt;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture as AuthzBoxFuture, DenyReason,
    FilterPlan, FilterRequest,
};
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::http::{Body, Request, Router, StatusCode};
use kxed_core::plugin::AppState;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, ClientIp, GuardName, Identity, RequestContext};
use kxed_plugins::rpc::jsonrpc::JsonRpcPlugin;
use kxed_runtime::procedure::{LayerKey, ProcedureDescriptor, ProcedureLayer, ProcedureLayers};
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

struct TestAuthorizer;

impl Authorizer for TestAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> AuthzBoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed = request.principal.id() == "admin" && request.action == "role:admin";
        Box::pin(async move {
            if allowed {
                Ok(AuthzDecision::allow(vec!["test-admin".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> AuthzBoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

/// 进程内计数限流层：超出配额时返回 429 `rate_limited` + `Retry-After`。
struct FixedQuotaLayer {
    seen: AtomicU32,
}

impl FixedQuotaLayer {
    fn new() -> Self {
        Self {
            seen: AtomicU32::new(0),
        }
    }
}

impl ProcedureLayer for FixedQuotaLayer {
    fn accepts(&self, argument: &(dyn Any + Send + Sync)) -> Result<(), String> {
        if argument.is::<u32>() {
            Ok(())
        } else {
            Err("expected u32 quota".to_owned())
        }
    }

    fn before<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _procedure: &'static ProcedureDescriptor,
        _key: &'a LayerKey,
        argument: &'static (dyn Any + Send + Sync),
    ) -> BoxFuture<'a, Result<(), AppErr>> {
        let limit = argument.downcast_ref::<u32>().copied().unwrap_or(1);
        let hits = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
        Box::pin(async move {
            if hits > limit {
                Err(
                    AppErr::new(StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded")
                        .with_code("rate_limited")
                        .with_retry_after(Duration::from_secs(15)),
                )
            } else {
                Ok(())
            }
        })
    }
}

pub(crate) async fn boot(plugin: JsonRpcPlugin) -> RunningPluginHarness {
    let authorizer: Arc<dyn Authorizer> = Arc::new(TestAuthorizer);
    let layers = ProcedureLayers::new().with("rate_limit", FixedQuotaLayer::new());

    PluginHarness::new()
        .state(authorizer)
        .state(layers)
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .unwrap()
}

/// 包装 Router：按 `x-test-user` / `x-test-scheme` 注入测试请求上下文与身份。
pub(crate) fn with_test_context(http: Router, app: AppState) -> Router {
    http.layer(from_fn(move |mut request: Request, next: Next| {
        let app = app.clone();
        async move {
            let context = RequestContext::new("jsonrpc-test", app);
            if let Some(subject) = request
                .headers()
                .get("x-test-user")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
            {
                let scheme = request
                    .headers()
                    .get("x-test-scheme")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("bearer")
                    .to_owned();
                let guard = GuardName::new("user").unwrap();
                let identity = Identity::new(guard, subject, scheme).unwrap();
                context.set_identity(Arc::new(identity)).unwrap();
            }
            request.extensions_mut().insert(context);
            request
                .extensions_mut()
                .insert(ClientIp(std::net::IpAddr::from([127, 0, 0, 1])));
            next.run(request).await
        }
    }))
}

pub(crate) async fn post_raw(
    http: &Router,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, Vec<u8>) {
    post_raw_impl(http, path, headers, body, true).await
}

pub(crate) async fn post_raw_exact_headers(
    http: &Router,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, Vec<u8>) {
    post_raw_impl(http, path, headers, body, false).await
}

async fn post_raw_impl(
    http: &Router,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
    default_json_ct: bool,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::post(path);
    let mut has_ct = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_ct = true;
        }
        builder = builder.header(*name, *value);
    }
    if default_json_ct && !has_ct {
        builder = builder.header("content-type", "application/json");
    }
    let request = builder.body(Body::from(body.to_owned())).unwrap();
    let response = http.call_oneshot(request).await;
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, bytes)
}

pub(crate) async fn post_json(
    http: &Router,
    path: &str,
    headers: &[(&str, &str)],
    payload: &Value,
) -> (StatusCode, Option<Value>) {
    let raw = serde_json::to_string(payload).unwrap();
    let (status, bytes) = post_raw(http, path, headers, &raw).await;
    let parsed = if bytes.is_empty() {
        None
    } else {
        Some(serde_json::from_slice(&bytes).unwrap())
    };
    (status, parsed)
}

pub(crate) async fn serve_router(router: Router) -> String {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = router.into_service();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let service = service.clone();
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                loop {
                    let mut req_line = String::new();
                    match reader.read_line(&mut req_line).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let mut parts = req_line.trim_end().splitn(3, ' ');
                    let (Some(method), Some(uri)) = (parts.next(), parts.next()) else {
                        break;
                    };
                    let mut builder = Request::builder().method(method).uri(uri);
                    let mut content_length: usize = 0;
                    let mut is_chunked = false;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if trimmed.is_empty() {
                            break;
                        }
                        if let Some((name, value)) = trimmed.split_once(':') {
                            let val = value.trim();
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length = val.parse().unwrap_or(0);
                            } else if name.eq_ignore_ascii_case("transfer-encoding")
                                && val.to_ascii_lowercase().contains("chunked")
                            {
                                is_chunked = true;
                            }
                            builder = builder.header(name.trim(), val);
                        }
                    }
                    let mut body_bytes = Vec::new();
                    if is_chunked {
                        loop {
                            let mut size_line = String::new();
                            if reader.read_line(&mut size_line).await.unwrap_or(0) == 0 {
                                break;
                            }
                            let size = usize::from_str_radix(
                                size_line.trim().split(';').next().unwrap_or("0"),
                                16,
                            )
                            .unwrap_or(0);
                            if size == 0 {
                                let mut crlf = String::new();
                                let _ = reader.read_line(&mut crlf).await;
                                break;
                            }
                            let mut chunk = vec![0u8; size];
                            if reader.read_exact(&mut chunk).await.is_err() {
                                return;
                            }
                            body_bytes.extend_from_slice(&chunk);
                            let mut crlf = [0u8; 2];
                            let _ = reader.read_exact(&mut crlf).await;
                        }
                    } else if content_length > 0 {
                        body_bytes.resize(content_length, 0);
                        if reader.read_exact(&mut body_bytes).await.is_err() {
                            return;
                        }
                    }
                    let req = builder.body(Body::from(body_bytes)).unwrap();
                    let resp = service.call(req).await;
                    let status = resp.status();
                    let headers = resp.headers().clone();
                    let resp_body = resp.into_body().collect().await.unwrap().to_bytes();
                    let mut head = format!(
                        "HTTP/1.1 {} {}\r\ncontent-length: {}\r\nconnection: close\r\n",
                        status.as_u16(),
                        status.canonical_reason().unwrap_or(""),
                        resp_body.len()
                    );
                    for (name, value) in &headers {
                        if !name.as_str().eq_ignore_ascii_case("content-length")
                            && !name.as_str().eq_ignore_ascii_case("connection")
                            && !name.as_str().eq_ignore_ascii_case("transfer-encoding")
                            && let Ok(val) = value.to_str()
                        {
                            head.push_str(&format!("{name}: {val}\r\n"));
                        }
                    }
                    head.push_str("\r\n");
                    if writer.write_all(head.as_bytes()).await.is_err() {
                        break;
                    }
                    if writer.write_all(&resp_body).await.is_err() {
                        break;
                    }
                    let _ = writer.flush().await;
                    break;
                }
            });
        }
    });
    format!("http://{address}")
}
