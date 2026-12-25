//! 命名路由：名字随路由进路由表，重名是启动错误，handler 里 `ctx.route_url` 按名字生成编码后的路径。

use crate::protocol::{Router, get};
use crate::server::RuntimeConfig;
use crate::{App, AppCtx, AppErr};
use kxed_core::http::extract::Query;
use std::collections::HashMap;

fn names(router: &Router) -> Vec<(&str, Option<&str>)> {
    router
        .route_table()
        .iter()
        .map(|info| (info.path.as_str(), info.name.as_deref()))
        .collect()
}

#[test]
fn route_name_is_recorded_with_the_full_path_of_its_group() {
    let mut router = Router::new();
    router
        .route("/", get(|| async {}).name("home"))
        .route("/about", get(|| async {}))
        .group("/admin", |admin| {
            admin.route("/users/{id}", get(|| async {}).name("admin.users.show"));
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    assert_eq!(
        names(&router),
        [
            ("/", Some("home")),
            ("/about", None),
            ("/admin/users/{id}", Some("admin.users.show")),
        ]
    );
    let table = router.route_names();
    assert_eq!(table.path("admin.users.show"), Some("/admin/users/{id}"));
}

#[test]
fn route_name_duplicates_and_empty_names_are_startup_errors() {
    let mut router = Router::new();
    router
        .route("/orders", get(|| async {}).name("orders"))
        .route("/orders/all", get(|| async {}).name("orders"))
        .route("/blank", get(|| async {}).name(""))
        .group("/v2", |v2| {
            v2.route("/orders", get(|| async {}).name("orders"));
        });
    assert_eq!(
        router.startup_errors.len(),
        3,
        "{:?}",
        router.startup_errors
    );
    assert!(
        router.startup_errors[0]
            .contains("duplicate route name \"orders\": /orders/all and /orders"),
        "{:?}",
        router.startup_errors
    );
    assert!(router.startup_errors[1].contains("/blank has an empty name"));
    assert!(router.startup_errors[2].contains("/v2/orders and /orders"));
}

#[tokio::test]
async fn route_name_duplicate_fails_start() {
    let app = App::new()
        .config(RuntimeConfig::ephemeral().expect("ephemeral config"))
        .routes(|router| {
            router
                .route("/a", get(|| async {}).name("same"))
                .route("/b", get(|| async {}).name("same"));
        });
    let error = app
        .start()
        .await
        .err()
        .expect("a duplicate route name fails start");
    assert!(
        error.to_string().contains("duplicate route name \"same\""),
        "{error}"
    );
}

async fn link(ctx: AppCtx, Query(query): Query<HashMap<String, String>>) -> Result<String, AppErr> {
    let name = query.get("name").map(String::as_str).unwrap_or_default();
    let params: Vec<(&str, &str)> = query
        .iter()
        .filter(|(key, _)| key.as_str() != "name")
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    ctx.route_url(name, &params)
}

/// 运行中的应用把路由名交给 `AppCtx`：生成的路径逐段编码，名字不存在、缺参与跨段的值都是 500 `http_route_not_found`。
#[tokio::test]
async fn route_name_resolves_through_the_running_app() {
    let running = App::new()
        .config(RuntimeConfig::ephemeral().expect("ephemeral config"))
        .routes(|router| {
            router.route("/link", get(link)).group("/shop", |shop| {
                shop.route("/orders/{id}", get(|| async {}).name("orders.show"));
            });
        })
        .start()
        .await
        .expect("app start");
    let client = reqwest::Client::new();
    let link = |query: &str| {
        client
            .get(format!("http://{}/link?{query}", running.http_addr()))
            .send()
    };
    let resolved = link("name=orders.show&id=a%3Fb%201")
        .await
        .expect("request");
    assert_eq!(resolved.status(), 200);
    assert_eq!(
        resolved.text().await.expect("body"),
        "/shop/orders/a%3Fb%201"
    );

    for query in [
        "name=orders.missing&id=1",
        "name=orders.show",
        "name=orders.show&id=a%2Fb",
        "name=orders.show&id=..",
    ] {
        let failed = link(query).await.expect("request");
        assert_eq!(failed.status(), 500, "{query}");
        let body: serde_json::Value =
            serde_json::from_str(&failed.text().await.expect("body")).expect("json error body");
        assert_eq!(body["error"], "http_route_not_found", "{query}");
    }
    running.shutdown().await.expect("app shutdown");
}
