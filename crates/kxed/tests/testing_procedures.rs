//! `TestApp::call` 与 `subscribe` 走与 HTTP 相同的流水线，按名字调用。

use futures_util::StreamExt;
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::json;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct Tick {
    pub n: u64,
}

#[query(name = "testapp_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[subscription(name = "testapp_it.ticks", public)]
async fn ticks(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter(
        (0..2).map(|n| Ok(Tick { n })),
    )))
}

async fn start() -> TestApp {
    TestApp::start(App::new().config(kxed::testing::config()))
        .await
        .expect("start")
}

#[tokio::test]
async fn call_runs_a_procedure_by_name() {
    let app = start().await;
    let value = app.call("testapp_it.ping", ()).await.expect("call");
    assert_eq!(value, json!("pong"));
    app.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn subscribe_yields_the_stream_elements() {
    let app = start().await;
    let mut stream = app
        .subscribe("testapp_it.ticks", ())
        .await
        .expect("subscribe");
    let first = stream.next().await.expect("an item").expect("ok");
    assert_eq!(first.value, json!({ "n": 0 }));
    app.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn call_rejects_a_subscription() {
    let app = start().await;
    let error = app
        .call("testapp_it.ticks", ())
        .await
        .expect_err("a stream");
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    app.shutdown().await.expect("shutdown");
}
