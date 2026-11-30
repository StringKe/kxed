use super::spa_etag::{
    append_vary_accept, matches_if_none_match, resolve_file, EtagCache, ResolvedPath,
};
use super::ConfinedBackend;
use crate::runtime::StaticSpa;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_SECURITY_POLICY, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router as AxumRouter;
use std::convert::Infallible;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_http::services::fs::DefaultServeDirFallback;
use tower_http::services::ServeDir;
use tower_service::Service;

type ConfinedServeDir = ServeDir<DefaultServeDirFallback, ConfinedBackend>;

const ASSETS_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const NO_CACHE_CONTROL: &str = "no-cache";

pub(super) fn mount(router: AxumRouter, config: &StaticSpa) -> Result<AxumRouter, String> {
    let root = std::fs::canonicalize(&config.dir)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            format!(
                "static_files.spa.dir {} is not a readable directory",
                config.dir.display()
            )
        })?;
    std::fs::read_dir(&root).map_err(|_| {
        format!(
            "static_files.spa.dir {} is not a readable directory",
            config.dir.display()
        )
    })?;
    let index_path = std::fs::canonicalize(root.join(&config.index))
        .ok()
        .filter(|path| path.starts_with(&root) && path.is_file())
        .ok_or_else(|| {
            format!(
                "static_files.spa.index {} does not exist inside {}",
                config.index.display(),
                config.dir.display()
            )
        })?;
    std::fs::File::open(&index_path).map_err(|_| {
        format!(
            "static_files.spa.index {} is not readable",
            config.index.display()
        )
    })?;
    let index_uri = format!(
        "/{}",
        config
            .index
            .to_string_lossy()
            .trim_start_matches('/')
            .replace('\\', "/")
    );
    let mut serve = ServeDir::with_backend(&root, ConfinedBackend::new(root.clone()))
        .append_index_html_on_directories(false);
    if config.precompressed_gzip {
        serve = serve.precompressed_gzip();
    }
    if config.precompressed_br {
        serve = serve.precompressed_br();
    }
    if config.precompressed_zstd {
        serve = serve.precompressed_zstd();
    }
    let service = SpaService {
        inner: Arc::new(SpaState {
            root,
            index_path,
            index_uri,
            assets_prefix: config.assets_prefix.clone(),
            api_prefixes: config.api_prefixes.clone(),
            csp: config.csp.clone(),
            etag_cache: EtagCache::new(),
        }),
        serve,
    };
    let spa_router = AxumRouter::new().fallback_service(service);
    kxed_core::catch_route_conflict(move || router.merge(spa_router)).map_err(|panic| {
        format!("static_files.spa conflicts with an application fallback: {panic}")
    })
}

#[derive(Clone)]
struct SpaService {
    inner: Arc<SpaState>,
    serve: ConfinedServeDir,
}

struct SpaState {
    root: PathBuf,
    index_path: PathBuf,
    index_uri: String,
    assets_prefix: String,
    api_prefixes: Vec<String>,
    csp: HeaderValue,
    etag_cache: EtagCache,
}

impl Service<Request> for SpaService {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let state = Arc::clone(&self.inner);
        let serve = self.serve.clone();
        Box::pin(async move { Ok(handle(state, serve, request).await) })
    }
}

async fn handle(state: Arc<SpaState>, serve: ConfinedServeDir, request: Request) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let raw_path = request.uri().path().to_owned();
    if is_api_path(&raw_path, &state.api_prefixes) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match resolve_file(&state.root, &raw_path).await {
        ResolvedPath::File(resolved) => {
            if is_under_prefix(&raw_path, &state.assets_prefix) {
                serve_asset(state, serve, request).await
            } else {
                serve_revalidated(state, serve, request, resolved, false).await
            }
        }
        ResolvedPath::EscapedSymlink => StatusCode::NOT_FOUND.into_response(),
        ResolvedPath::Missing => {
            if should_fallback(&raw_path, request.headers()) {
                let fallback_req = rewrite_for_index(request, &state.index_uri);
                let index = state.index_path.clone();
                serve_revalidated(state, serve, fallback_req, index, true).await
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
    }
}

async fn serve_asset(
    state: Arc<SpaState>,
    mut serve: ConfinedServeDir,
    request: Request,
) -> Response {
    let response = match serve.call(request).await {
        Ok(response) => response.into_response(),
        Err(error) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response()
        }
    };
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        let mut response = response;
        let headers = response.headers_mut();
        headers.insert(
            CACHE_CONTROL,
            HeaderValue::from_static(ASSETS_CACHE_CONTROL),
        );
        headers.insert(CONTENT_SECURITY_POLICY, state.csp.clone());
        return response;
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn serve_revalidated(
    state: Arc<SpaState>,
    mut serve: ConfinedServeDir,
    mut request: Request,
    file_path: PathBuf,
    is_fallback: bool,
) -> Response {
    let etag = match state.etag_cache.get_or_compute(&file_path).await {
        Ok(etag) => etag,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if matches_if_none_match(request.headers(), &etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        let headers = response.headers_mut();
        headers.insert(ETAG, etag);
        headers.insert(CACHE_CONTROL, HeaderValue::from_static(NO_CACHE_CONTROL));
        headers.insert(CONTENT_SECURITY_POLICY, state.csp.clone());
        if is_fallback {
            append_vary_accept(headers);
        }
        return response;
    }
    // 去掉客户端条件头，避免 ServeDir 以 mtime ETag 干扰内容哈希重验证。
    request.headers_mut().remove(IF_NONE_MATCH);
    request.headers_mut().remove(IF_MODIFIED_SINCE);
    let mut response = match serve.call(request).await {
        Ok(response) => response.into_response(),
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if !response.status().is_success() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let headers = response.headers_mut();
    headers.insert(ETAG, etag);
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(NO_CACHE_CONTROL));
    headers.insert(CONTENT_SECURITY_POLICY, state.csp.clone());
    if is_fallback {
        append_vary_accept(headers);
    }
    response
}

fn is_api_path(raw_path: &str, prefixes: &[String]) -> bool {
    let canonical = kxed_core::canonical_path(raw_path);
    prefixes.iter().any(|prefix| {
        matches_segment_prefix(raw_path, prefix)
            || canonical
                .as_deref()
                .is_some_and(|path| matches_segment_prefix(path, prefix))
    })
}

fn matches_segment_prefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_under_prefix(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn should_fallback(raw_path: &str, headers: &HeaderMap) -> bool {
    if last_segment_has_dot(raw_path) {
        return false;
    }
    headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("text/html"))
}

fn last_segment_has_dot(raw_path: &str) -> bool {
    let trimmed = raw_path.trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .is_some_and(|segment| segment.contains('.'))
}

fn rewrite_for_index(request: Request, index_uri: &str) -> Request {
    let (mut parts, _) = request.into_parts();
    parts.uri = index_uri.parse::<Uri>().expect("validated index uri");
    Request::from_parts(parts, Body::empty())
}
