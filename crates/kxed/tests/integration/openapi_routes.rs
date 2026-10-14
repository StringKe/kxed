//! `Router::api` 一条登记同时挂路由与进文档：组前缀进文档路径，写错的路径成为启动错误且不进文档。

use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::Value;

#[utoipa::path(get, path = "/notes", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn list(page: PageQuery) -> Result<Collection<String>, AppErr> {
    Ok(Collection::paged(vec!["first".to_owned()], 1, &page))
}

#[utoipa::path(post, path = "/notes", responses((status = 201, description = "Created")))]
async fn create() -> StatusCode {
    StatusCode::CREATED
}

#[utoipa::path(get, path = "metrics", responses((status = 200, description = "Never mounted")))]
async fn misspelled() -> &'static str {
    "never mounted"
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grouped_api_routes_serve_and_appear_with_their_prefix() {
    let app = App::new()
        .routes(|router| {
            router.group("/v1", |v1| {
                v1.api(routes!(list, create));
            });
        })
        .plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    app.get("/v1/notes?per_page=5")
        .await
        .assert_status(200)
        .assert_json_path("/meta/per_page", 5);
    app.post("/v1/notes").await.assert_status(201);
    let document: Value = app.get("/openapi.json").await.assert_status(200).json();
    let notes = &document["paths"]["/v1/notes"];
    assert!(
        notes["get"].is_object() && notes["post"].is_object(),
        "{notes}"
    );
    assert!(document["paths"].get("/notes").is_none(), "{document}");
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_path_without_a_leading_slash_fails_startup() {
    let app = App::new()
        .routes(|router| {
            router.api(routes!(misspelled));
        })
        .plugin(OpenApiPlugin::new());
    let error = TestApp::start(app).await.err().expect("startup fails");
    assert!(error.to_string().contains("must start with '/'"), "{error}");
}
