//! 每次 procedure 调用在统一入口计数，标签为 name、transport、origin 与 outcome；
//! 流的帧另按 family 计。进程内与 HTTP 入口走同一份计数，跨传输的数字才能比较。

use futures_util::StreamExt;
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::json;

#[query(name = "metrics_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[query(name = "metrics_it.denied", public)]
async fn denied(_ctx: &AppCtx) -> Result<(), AppErr> {
    Err(AppErr::forbidden().with_code("it_denied"))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct TicksInput {
    #[garde(skip)]
    id: String,
}

#[subscription(name = "metrics_it.ticks", public)]
async fn ticks(_ctx: &AppCtx, _input: TicksInput) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([
        Ok(1u32),
        Ok(2u32),
    ])))
}

async fn started() -> TestApp {
    TestApp::start(App::new().config(crate::ephemeral::config()))
        .await
        .expect("start")
}

async fn scrape(app: &TestApp) -> String {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/metrics", app.http_addr()))
        .send()
        .await
        .expect("scrape")
        .text()
        .await
        .expect("metrics text")
}

/// 一个 series 一行，标签按名字排序；断言按 grep 的方式找前缀加全部标签。
fn series(text: &str, family: &str, labels: &str) -> Option<u64> {
    text.lines()
        .find(|line| line.starts_with(&format!("{family}{{{labels}}}")))
        .and_then(|line| line.rsplit(' ').next())
        .and_then(|value| value.trim().parse().ok())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_calls_record_name_transport_origin_and_outcome() {
    let app = started().await;

    app.post_json("/_rpc/metrics_it.ping", &json!({}))
        .await
        .assert_status(200);
    app.post_json("/_rpc/metrics_it.denied", &json!({}))
        .await
        .assert_status(403);

    let text = scrape(&app).await;
    app.shutdown().await.unwrap();

    assert_eq!(
        series(
            &text,
            "kxed_procedure_calls_total",
            "name=\"metrics_it.ping\",transport=\"http\",origin=\"remote\",outcome=\"ok\"",
        ),
        Some(1),
        "{text}"
    );
    assert_eq!(
        series(
            &text,
            "kxed_procedure_calls_total",
            "name=\"metrics_it.denied\",transport=\"http\",origin=\"remote\",outcome=\"it_denied\"",
        ),
        Some(1),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_process_calls_and_stream_frames_are_counted() {
    let app = started().await;

    let value = app.call("metrics_it.ping", json!({})).await.expect("call");
    assert_eq!(value, json!("pong"));
    let mut stream = app
        .subscribe("metrics_it.ticks", json!({ "id": "one" }))
        .await
        .expect("subscribe");
    let first = stream.next().await.expect("frame").expect("item");
    let second = stream.next().await.expect("frame").expect("item");
    assert_eq!(
        (first.value.clone(), second.value.clone()),
        (json!(1), json!(2))
    );

    let text = scrape(&app).await;
    app.shutdown().await.unwrap();

    assert_eq!(
        series(
            &text,
            "kxed_procedure_calls_total",
            "name=\"metrics_it.ping\",transport=\"http\",origin=\"local\",outcome=\"ok\"",
        ),
        Some(1),
        "{text}"
    );
    assert_eq!(
        series(
            &text,
            "kxed_procedure_stream_frames_total",
            "name=\"metrics_it.ticks\",transport=\"http\"",
        ),
        Some(2),
        "{text}"
    );
}
