use super::{json_of, rows_at};
use crate::app::cli::builtin::routes::ROUTES;
use crate::app::config_check_tests::runtime_with;
use crate::protocol::ResourceRoutes;
use crate::App;
use kxed_core::command::ParsedArgs;
use serde_json::json;

/// 资源路由逐条进 `routes`：每个动作一行，带方法与路由名，没给的动作没有行。
#[tokio::test]
async fn routes_lists_resource_routes_with_their_names() {
    let app = App::new().config(runtime_with(&[])).routes(|router| {
        router.resource(
            "posts",
            ResourceRoutes::new()
                .index(|| async { "index" })
                .update(|| async { "update" }),
        );
    });
    let table = json_of(&ROUTES, app, ParsedArgs::new()).await;
    let listed = |path: &str| -> Vec<(serde_json::Value, serde_json::Value)> {
        rows_at(&table, path)
            .into_iter()
            .map(|row| (row["method"].clone(), row["name"].clone()))
            .collect()
    };
    assert_eq!(listed("/posts"), [(json!(["GET"]), json!("posts.index"))]);
    assert_eq!(
        listed("/posts/{id}"),
        [(json!(["PUT", "PATCH"]), json!("posts.update"))]
    );
    assert!(listed("/posts/create").is_empty(), "{table}");
    assert!(listed("/posts/{id}/edit").is_empty(), "{table}");
}
