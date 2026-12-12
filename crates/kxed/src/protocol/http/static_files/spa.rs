use super::inject::{is_html_file, serve_injected_html, SpaHeadInjector, SpaInjection};
use super::spa_etag::{
    append_vary_accept, matches_if_none_match, resolve_file, EtagCache, ResolvedPath,
};
use super::spa_match::{
    is_api_path, is_immutable, is_page_navigation, last_segment_has_dot, rewrite_uri_path,
    should_fallback, trailing_slash_redirect, SpaIndex,
};
use super::ConfinedBackend;
use crate::server::StaticSpa;
use axum::extract::Request;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH,
};
use axum::http::{HeaderValue, Method, StatusCode};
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

pub(super) fn mount(router: AxumRouter, configs: &[StaticSpa]) -> Result<AxumRouter, String> {
    let mut entries = Vec::with_capacity(configs.len());
    for config in configs {
        let entry = build_entry(config)?;
        entries.push((config.host.clone(), config.route.clone(), entry));
    }
    let service = SpaService {
        index: Arc::new(SpaIndex::build(entries)),
    };
    let spa_router = AxumRouter::new().fallback_service(service);
    kxed_core::catch_route_conflict(move || router.merge(spa_router)).map_err(|panic| {
        format!("static_files.spa conflicts with an application fallback: {panic}")
    })
}

fn build_entry(config: &StaticSpa) -> Result<SpaEntry, String> {
    let source = &config.source;
    let root = std::fs::canonicalize(&config.dir)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            format!(
                "{source}.dir {} is not a readable directory",
                config.dir.display()
            )
        })?;
    std::fs::read_dir(&root).map_err(|_| {
        format!(
            "{source}.dir {} is not a readable directory",
            config.dir.display()
        )
    })?;
    let index_path = std::fs::canonicalize(root.join(&config.index))
        .ok()
        .filter(|path| path.starts_with(&root) && path.is_file())
        .ok_or_else(|| {
            format!(
                "{source}.index {} does not exist inside {}",
                config.index.display(),
                config.dir.display()
            )
        })?;
    std::fs::File::open(&index_path)
        .map_err(|_| format!("{source}.index {} is not readable", config.index.display()))?;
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
    Ok(SpaEntry {
        route: config.route.clone(),
        root,
        index_path,
        index_uri,
        immutable: config.immutable.clone(),
        api_prefixes: config.api_prefixes.clone(),
        csp: config.csp.clone(),
        clean_urls: config.clean_urls,
        fallback_extensions: config.fallback_extensions.clone(),
        navigation_accept_any: config.navigation_accept_any,
        etag_cache: EtagCache::new(),
        serve,
    })
}

#[derive(Clone)]
struct SpaService {
    index: Arc<SpaIndex<SpaEntry>>,
}

struct SpaEntry {
    route: String,
    root: PathBuf,
    index_path: PathBuf,
    index_uri: String,
    immutable: Vec<glob::Pattern>,
    api_prefixes: Vec<String>,
    csp: HeaderValue,
    clean_urls: bool,
    fallback_extensions: Vec<String>,
    navigation_accept_any: bool,
    etag_cache: EtagCache,
    serve: ConfinedServeDir,
}

impl Service<Request> for SpaService {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let index = Arc::clone(&self.index);
        Box::pin(async move { Ok(handle(index, request).await) })
    }
}

async fn handle(index: Arc<SpaIndex<SpaEntry>>, request: Request) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let req_host = match crate::protocol::extract_request_host(&request) {
        Ok(host) => host,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let raw_path = request.uri().path().to_owned();
    let Some((entry, rel_path)) = index.select(req_host.as_deref(), &raw_path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let rel_path = rel_path.to_owned();
    if is_api_path(&raw_path, &entry.api_prefixes)
        || (!rel_path.is_empty() && is_api_path(&rel_path, &entry.api_prefixes))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    if entry.route != "/" && rel_path.is_empty() {
        return if is_page_navigation("", request.headers(), entry.navigation_accept_any) {
            trailing_slash_redirect(&entry.route, request.uri().query())
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
    }
    let injection = if is_immutable(&rel_path, &entry.immutable) {
        None
    } else {
        request
            .extensions()
            .get::<SpaHeadInjector>()
            .and_then(|injector| injector.resolve(&request))
            .filter(|inj| !inj.is_empty())
    };
    let request = if entry.route != "/" {
        let Some(rewritten) = rewrite_uri_path(request, &rel_path) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        rewritten
    } else {
        request
    };
    handle_entry(entry, &rel_path, request, injection).await
}

async fn handle_entry(
    entry: &SpaEntry,
    rel_path: &str,
    request: Request,
    injection: Option<SpaInjection>,
) -> Response {
    match resolve_file(&entry.root, rel_path).await {
        ResolvedPath::File(resolved) => {
            if is_immutable(rel_path, &entry.immutable) {
                serve_asset(entry, request).await
            } else {
                serve_revalidated(entry, request, resolved, false, injection).await
            }
        }
        ResolvedPath::EscapedSymlink => StatusCode::NOT_FOUND.into_response(),
        ResolvedPath::Missing => {
            if entry.clean_urls {
                match resolve_clean_url(&entry.root, rel_path).await {
                    CleanUrlMatch::Hit(uri_path, resolved) => {
                        let Some(rewritten) = rewrite_uri_path(request, &uri_path) else {
                            return StatusCode::NOT_FOUND.into_response();
                        };
                        return serve_revalidated(entry, rewritten, resolved, true, injection)
                            .await;
                    }
                    CleanUrlMatch::EscapedSymlink => return StatusCode::NOT_FOUND.into_response(),
                    CleanUrlMatch::Miss => {}
                }
            }
            if should_fallback(
                rel_path,
                request.headers(),
                &entry.fallback_extensions,
                entry.navigation_accept_any,
            ) {
                let Some(fallback_req) = rewrite_uri_path(request, &entry.index_uri) else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                serve_revalidated(
                    entry,
                    fallback_req,
                    entry.index_path.clone(),
                    true,
                    injection,
                )
                .await
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
    }
}

enum CleanUrlMatch {
    Hit(String, PathBuf),
    EscapedSymlink,
    Miss,
}

async fn resolve_clean_url(root: &std::path::Path, rel_path: &str) -> CleanUrlMatch {
    let trimmed = rel_path.trim_end_matches('/');
    if trimmed.is_empty() {
        return CleanUrlMatch::Miss;
    }
    if !rel_path.ends_with('/') && !last_segment_has_dot(trimmed) {
        let html_uri = format!("{trimmed}.html");
        match resolve_file(root, &html_uri).await {
            ResolvedPath::File(resolved) => return CleanUrlMatch::Hit(html_uri, resolved),
            ResolvedPath::EscapedSymlink => return CleanUrlMatch::EscapedSymlink,
            ResolvedPath::Missing => {}
        }
    }
    let dir_index_uri = format!("{trimmed}/index.html");
    match resolve_file(root, &dir_index_uri).await {
        ResolvedPath::File(resolved) => CleanUrlMatch::Hit(dir_index_uri, resolved),
        ResolvedPath::EscapedSymlink => CleanUrlMatch::EscapedSymlink,
        ResolvedPath::Missing => CleanUrlMatch::Miss,
    }
}

async fn serve_asset(entry: &SpaEntry, request: Request) -> Response {
    let mut serve = entry.serve.clone();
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
        headers.insert(CONTENT_SECURITY_POLICY, entry.csp.clone());
        return response;
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn serve_revalidated(
    entry: &SpaEntry,
    mut request: Request,
    file_path: PathBuf,
    vary_accept: bool,
    injection: Option<SpaInjection>,
) -> Response {
    if let Some(injection) = injection.filter(|_| is_html_file(&file_path)) {
        return serve_injected_html(
            &file_path,
            request.method(),
            request.headers(),
            &injection,
            &entry.csp,
            vary_accept,
        )
        .await;
    }
    let etag = match entry.etag_cache.get_or_compute(&file_path).await {
        Ok(etag) => etag,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if matches_if_none_match(request.headers(), &etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        let headers = response.headers_mut();
        headers.insert(ETAG, etag);
        headers.insert(CACHE_CONTROL, HeaderValue::from_static(NO_CACHE_CONTROL));
        headers.insert(CONTENT_SECURITY_POLICY, entry.csp.clone());
        if vary_accept {
            append_vary_accept(headers);
        }
        return response;
    }
    // 去掉客户端条件头，避免 ServeDir 以 mtime ETag 干扰内容哈希重验证。
    request.headers_mut().remove(IF_NONE_MATCH);
    request.headers_mut().remove(IF_MODIFIED_SINCE);
    let mut serve = entry.serve.clone();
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
    headers.insert(CONTENT_SECURITY_POLICY, entry.csp.clone());
    if vary_accept {
        append_vary_accept(headers);
    }
    response
}
