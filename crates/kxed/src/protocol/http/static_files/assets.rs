use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, Request, Response, StatusCode};
use kxed_web_site::AssetManifest;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

const IMMUTABLE_CACHE_CONTROL: HeaderValue =
    HeaderValue::from_static("public, max-age=31536000, immutable");

/// 静态资源缓存控制层：查询串携带与指纹表匹配的 `?h=<8hex>` 时下发强缓存 `immutable`，否则回退默认 `Cache-Control`。
#[derive(Clone)]
pub(super) struct AssetCacheLayer {
    route_prefix: Arc<str>,
    manifest: Arc<AssetManifest>,
    default_cache_control: Option<HeaderValue>,
}

impl AssetCacheLayer {
    pub(super) fn new(
        route_prefix: String,
        manifest: Arc<AssetManifest>,
        default_cache_control: Option<HeaderValue>,
    ) -> Self {
        Self {
            route_prefix: route_prefix.into(),
            manifest,
            default_cache_control,
        }
    }
}

impl<S> Layer<S> for AssetCacheLayer {
    type Service = AssetCacheService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AssetCacheService {
            inner,
            route_prefix: Arc::clone(&self.route_prefix),
            manifest: Arc::clone(&self.manifest),
            default_cache_control: self.default_cache_control.clone(),
        }
    }
}

#[derive(Clone)]
pub(super) struct AssetCacheService<S> {
    inner: S,
    route_prefix: Arc<str>,
    manifest: Arc<AssetManifest>,
    default_cache_control: Option<HeaderValue>,
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for AssetCacheService<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>>,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<ReqBody>) -> Self::Future {
        let full_path = join_mount_path(&self.route_prefix, request.uri().path());
        let is_immutable = self
            .manifest
            .matches_query(&full_path, request.uri().query());
        let default_cache_control = self.default_cache_control.clone();
        let future = self.inner.call(request);
        Box::pin(async move {
            let mut response = future.await?;
            let cacheable =
                response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
            if is_immutable && cacheable {
                response
                    .headers_mut()
                    .insert(CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL);
            } else if let Some(value) = default_cache_control {
                response.headers_mut().entry(CACHE_CONTROL).or_insert(value);
            }
            Ok(response)
        })
    }
}

fn join_mount_path(prefix: &str, nested_path: &str) -> String {
    let prefix = prefix.trim_end_matches('/');
    if nested_path.starts_with('/') {
        format!("{prefix}{nested_path}")
    } else {
        format!("{prefix}/{nested_path}")
    }
}
