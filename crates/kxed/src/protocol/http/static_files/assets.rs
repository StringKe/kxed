use kxed_core::http::header::CACHE_CONTROL;
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::{HeaderValue, Request, StatusCode};
use kxed_web_site::AssetManifest;
use std::sync::Arc;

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

impl Middleware for AssetCacheLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let route_prefix = Arc::clone(&self.route_prefix);
        let manifest = Arc::clone(&self.manifest);
        let default_cache_control = self.default_cache_control.clone();
        BoxHttpService::from_fn(move |request: Request| {
            let route_prefix = Arc::clone(&route_prefix);
            let manifest = Arc::clone(&manifest);
            let default_cache_control = default_cache_control.clone();
            let next = next.clone();
            async move {
                let full_path = join_mount_path(&route_prefix, request.uri().path());
                let is_immutable = manifest.matches_query(&full_path, request.uri().query());
                let mut response = next.call(request).await;
                let cacheable =
                    response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
                if is_immutable && cacheable {
                    response
                        .headers_mut()
                        .insert(CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL);
                } else if let Some(value) = default_cache_control {
                    response.headers_mut().entry(CACHE_CONTROL).or_insert(value);
                }
                response
            }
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
