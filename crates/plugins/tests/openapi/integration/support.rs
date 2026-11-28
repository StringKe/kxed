use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::{AppErr, Collection, CursorQuery, PageQuery};
use kxed_plugins::openapi::{utoipa, RouteDocs};
use tower::ServiceExt;

#[utoipa::path(get, path = "/notes", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
pub async fn notes(page: PageQuery) -> Result<Collection<String>, AppErr> {
    Ok(Collection::paged(Vec::new(), 0, &page))
}

#[utoipa::path(get, path = "/feed", params(CursorQuery), responses(
    (status = 200, body = Collection<String>),
))]
pub async fn feed(query: CursorQuery) -> Collection<String> {
    Collection::cursored(Vec::new(), None, &query)
}

/// 与 facade 的 `Router::api` 相同：每次 `routes!` 的路径进 `RouteDocs`，方法路由挂进 axum Router。
pub fn documented() -> (Router, RouteDocs) {
    let mut docs = RouteDocs::default();
    let mut router = Router::new();
    for (schemas, paths, route) in [
        kxed_plugins::openapi::routes!(notes),
        kxed_plugins::openapi::routes!(feed),
    ] {
        for (path, item) in paths.paths {
            router = router.route(&path, route.clone());
            docs.add(&path, item, schemas.clone());
        }
    }
    (router, docs)
}

pub async fn fetch(http: &Router, path: &str) -> (StatusCode, HeaderMap, String) {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}
