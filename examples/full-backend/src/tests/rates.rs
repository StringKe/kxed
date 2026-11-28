//! `App::provide(HttpFake)` 替换上游：handler 里的 `ctx.http()` 先经过它，测试不碰真实网络。

use super::{build_app, local_loader, run_app, token};
use crate::rates::UPSTREAM;
use kxed::plugins::http_client::{FakeResponse, HttpFake, Method};
use kxed::serde_json::json;

fn run_with<F: std::future::Future<Output = ()>>(
    fake: &HttpFake,
    scenario: impl FnOnce(kxed::testing::TestApp) -> F,
) {
    let fake = fake.clone();
    run_app(
        move || build_app(local_loader()).unwrap().provide(fake),
        scenario,
    );
}

#[test]
fn the_usd_rate_comes_from_the_upstream() {
    let fake = HttpFake::new().route(Method::GET, UPSTREAM, |_| {
        FakeResponse::json(&json!({ "base": "EUR", "usd": 1.08 }))
    });
    run_with(&fake, |running| async move {
        running
            .client()
            .with_token(token::user("1001"))
            .get_json("/rates/usd")
            .await
            .assert_status(200)
            .assert_json(json!({ "base": "EUR", "usd": 1.08 }));
        running.shutdown().await.unwrap();
    });
    fake.assert_sent_count(1);
}

/// 上游 503 可以重发，三次都失败后转成 503；上游 404 是结局已定，只发一次并转成 502。
#[test]
fn upstream_failures_map_to_their_failure_class() {
    let busy = HttpFake::new().route(Method::GET, UPSTREAM, |_| FakeResponse::status(503));
    run_with(&busy, |running| async move {
        running
            .client()
            .with_token(token::user("1001"))
            .get_json("/rates/usd")
            .await
            .assert_status(503)
            .assert_error_code("http_client_unavailable");
        running.shutdown().await.unwrap();
    });
    busy.assert_sent_count(3);

    let gone = HttpFake::new().route(Method::GET, UPSTREAM, |_| FakeResponse::status(404));
    run_with(&gone, |running| async move {
        running
            .client()
            .with_token(token::user("1001"))
            .get_json("/rates/usd")
            .await
            .assert_status(502)
            .assert_error_code("http_client_rejected");
        running.shutdown().await.unwrap();
    });
    gone.assert_sent_count(1);
}
