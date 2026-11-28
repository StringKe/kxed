//! `authz` 自动登记 `public` procedure 的 `/_rpc/<name>`，不用在 `public_paths` 里再写一次。

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::authz::AuthorizationPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::json;

#[query(name = "authz_pub.ping", public, get = "/api/authz-pub/items/{slug}")]
async fn ping(_ctx: &AppCtx, input: SlugInput) -> Result<String, AppErr> {
    Ok(format!("pong:{}", input.slug))
}

#[mutation(
    name = "authz_pub.remove",
    delete = "/api/authz-pub/items/{slug}",
    status = 204
)]
async fn remove(_ctx: &AppCtx, _input: SlugInput) -> Result<(), AppErr> {
    Ok(())
}

#[query(
    name = "authz_pub.public_item",
    public,
    get = "/api/authz-pub/orders/public"
)]
async fn public_item(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("public-list".to_owned())
}

#[query(name = "authz_pub.order_by_id", get = "/api/authz-pub/orders/{id}")]
async fn order_by_id(_ctx: &AppCtx, input: SlugInput) -> Result<String, AppErr> {
    Ok(format!("order:{}", input.slug))
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
struct SlugInput {
    #[serde(default)]
    #[garde(skip)]
    id: String,
    #[serde(default)]
    #[garde(length(max = 32))]
    slug: String,
}

#[query(name = "authz_pub.secret", get = "/api/authz-pub/secret")]
async fn secret(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("hidden".to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_public_procedure_is_reachable_without_listing_its_path() {
    let app = TestApp::start(
        App::new()
            .plugin(SessionPlugin::new())
            .plugin(AuthPlugin::new())
            .plugin(AuthorizationPlugin::new()),
    )
    .await
    .expect("start");

    app.post_json("/_rpc/authz_pub.ping", &json!({ "slug": "one" }))
        .await
        .assert_status(200);
    app.get("/api/authz-pub/items/one").await.assert_status(200);
    app.delete("/api/authz-pub/items/one")
        .await
        .assert_status(401);
    app.post_json("/_rpc/authz_pub.secret", &json!({}))
        .await
        .assert_status(401);
    app.get("/api/authz-pub/secret").await.assert_status(401);
    app.get("/api/authz-pub/orders/public")
        .await
        .assert_status(200);
    app.get("/api/authz-pub/orders/%70ublic")
        .await
        .assert_status(401);

    app.shutdown().await.unwrap();
}
