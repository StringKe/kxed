//! `only_public_targets()` 与 `http_client.only_public_targets`：解析到回环的域名、内网 IP 字面量都在发出前被拒，分类是 `Settled`；显式调用被拒转 422 `http_client_private_target_denied`，只由配置打开时转 500 `http_client_private_upstream_denied`；缺省不过滤，`HttpFake` 路由命中的请求不经过过滤。

use crate::{Upstream, client};
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass};
use kxed_plugins::http_client::{
    AppCtxHttp, FakeResponse, HttpClient, HttpClientError, HttpClientPlugin, HttpFake, Method,
};
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(500);

/// 同一个本机上游，host 换成解析到 127.0.0.1 或 ::1 的 `localhost`。
fn by_name(upstream: &Upstream, path: &str) -> String {
    upstream.url(path).replace("127.0.0.1", "localhost")
}

fn assert_rejected(error: HttpClientError) {
    assert!(
        matches!(error, HttpClientError::PrivateTarget { .. }),
        "{error}"
    );
    assert_refused(error, 422, "http_client_private_target_denied");
}

fn assert_refused(error: HttpClientError, status: u16, code: &str) {
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
    let app = AppErr::from(error);
    assert_eq!((app.status().as_u16(), app.code()), (status, Some(code)));
}

#[tokio::test]
async fn a_name_resolving_to_loopback_is_rejected_before_connecting() {
    let upstream = Upstream::answering(StatusCode::OK, "internal").await;
    let error = client(QUICK)
        .only_public_targets()
        .get(&by_name(&upstream, "/admin"))
        .retry(3, Duration::from_millis(10))
        .send()
        .await
        .unwrap_err();
    assert_rejected(error);
    assert_eq!(upstream.hits(), 0);

    let body = client(QUICK)
        .get(&by_name(&upstream, "/admin"))
        .receive_text()
        .await
        .unwrap();
    assert_eq!((body.as_str(), upstream.hits()), ("internal", 1));
}

#[tokio::test]
async fn internal_ip_literals_are_rejected_without_resolution() {
    let upstream = Upstream::answering(StatusCode::OK, "internal").await;
    let port = upstream.base.rsplit(':').next().unwrap().to_owned();
    for url in [
        upstream.url("/admin"),
        format!("http://[::ffff:127.0.0.1]:{port}/admin"),
        format!("http://2130706433:{port}/admin"),
        "http://[::1]:9/".to_owned(),
        "http://169.254.169.254/latest/meta-data".to_owned(),
        "http://100.100.100.200/latest/meta-data".to_owned(),
    ] {
        let error = client(QUICK)
            .only_public_targets()
            .get(&url)
            .send()
            .await
            .unwrap_err();
        assert_rejected(error);
    }
    assert_eq!(upstream.hits(), 0);
}

/// 只由配置拒绝时是部署问题（配置的上游解析到内网），500 带自己的 code；同一进程里显式要求的调用仍是 422，客户端能区分两种来源。
#[tokio::test]
async fn the_setting_filters_every_request_and_answers_apart_from_an_explicit_call() {
    let upstream = Upstream::answering(StatusCode::OK, "internal").await;
    let mut running = PluginHarness::new()
        .config_override("http_client.only_public_targets", "true")
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap();
    let http = AppCtx::new(running.app_state()).http().unwrap();
    for url in [by_name(&upstream, "/admin"), upstream.url("/admin")] {
        let error = http.get(&url).send().await.unwrap_err();
        assert!(
            matches!(error, HttpClientError::PrivateUpstream { .. }),
            "{error}"
        );
        assert_refused(error, 500, "http_client_private_upstream_denied");
        let error = http
            .only_public_targets()
            .get(&url)
            .send()
            .await
            .unwrap_err();
        assert_rejected(error);
    }
    assert_eq!(upstream.hits(), 0);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fake_routes_answer_first_and_stray_requests_are_still_filtered() {
    let upstream = Upstream::answering(StatusCode::OK, "internal").await;
    let fake = HttpFake::new()
        .route(Method::GET, "http://127.0.0.1/*", |_| {
            FakeResponse::text("faked")
        })
        .allow_stray();
    let http = HttpClient::fake(&fake).only_public_targets();
    let body = http
        .get("http://127.0.0.1/hook")
        .receive_text()
        .await
        .unwrap();
    assert_eq!(body, "faked");
    let error = http
        .get(&by_name(&upstream, "/admin"))
        .send()
        .await
        .unwrap_err();
    assert_rejected(error);
    assert_eq!(upstream.hits(), 0);
    fake.assert_sent_count(2);
}
