//! 仅限公网目标时 `RedirectPolicy` 的逐跳判定。本机只有回环地址，首跳用按名覆盖解析的 `public.test` 代替公网上游，连接池走正式构造步骤。

use super::pool::{variant_builder, ClientPoolKey};
use super::{HttpClient, ProtocolRetryPolicy, RedirectPolicy, TargetFilter};
use crate::http_client::{HttpClientConfig, HttpClientError, HttpResponse};
use axum::http::{header, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::{CallFailure, FailureClass};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const QUICK: Duration = Duration::from_millis(500);

/// `/start` 跳到 `/hop`，`/hop` 跳到 `target`，`/admin` 是不该被跳到的内部页面。
struct Chain {
    port: u16,
    starts: Arc<AtomicUsize>,
    landed: Arc<AtomicUsize>,
}

impl Chain {
    async fn to(target: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = target.replace("{port}", &port.to_string());
        let starts = Arc::new(AtomicUsize::new(0));
        let landed = Arc::new(AtomicUsize::new(0));
        let (start_hits, admin_hits) = (starts.clone(), landed.clone());
        let router = Router::new()
            .route(
                "/start",
                get(move || {
                    start_hits.fetch_add(1, Ordering::SeqCst);
                    async { (StatusCode::FOUND, [(header::LOCATION, "/hop")]) }
                }),
            )
            .route(
                "/hop",
                get(move || {
                    let target = target.clone();
                    async move { (StatusCode::FOUND, [(header::LOCATION, target)]) }
                }),
            )
            .route(
                "/admin",
                get(move || {
                    admin_hits.fetch_add(1, Ordering::SeqCst);
                    async { "internal" }
                }),
            );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            port,
            starts,
            landed,
        }
    }

    async fn get(
        &self,
        path: &str,
        redirect: RedirectPolicy,
        filter: TargetFilter,
    ) -> Result<HttpResponse, HttpClientError> {
        let settings = HttpClientConfig::default()
            .with_timeout(QUICK)
            .with_connect_timeout(QUICK);
        let mut client = HttpClient::new(&settings).unwrap();
        client.filter = filter;
        let key = ClientPoolKey {
            proxy_url: None,
            no_proxy: false,
            connect_timeout: QUICK,
            redirect,
            protocol_retry: ProtocolRetryPolicy::Default,
            public_only: true,
        };
        let built = variant_builder("kxed-test/1", &key, "GET test")
            .unwrap()
            .resolve("public.test", ([127, 0, 0, 1], self.port).into())
            .build()
            .unwrap();
        client.shared.variants.seed(key, built);
        client
            .get(&format!("http://public.test:{}{path}", self.port))
            .redirect(redirect)
            .retry(3, Duration::from_millis(10))
            .send()
            .await
    }

    fn hits(&self) -> (usize, usize) {
        (
            self.starts.load(Ordering::SeqCst),
            self.landed.load(Ordering::SeqCst),
        )
    }
}

fn assert_settled(error: &HttpClientError) {
    assert_eq!(error.class(), FailureClass::Settled);
    assert!(!error.may_have_executed());
}

#[tokio::test]
async fn a_later_hop_to_an_internal_target_is_rejected_and_not_retried() {
    for target in [
        "http://127.0.0.1:{port}/admin",
        "//127.1:{port}/admin",
        "http://2130706433:{port}/admin",
        "http://0x7f.0.0.1:{port}/admin",
        "http://017700000001:{port}/admin",
        "http://[::1]:{port}/admin",
        "http://[::ffff:127.0.0.1]:{port}/admin",
        "http://169.254.169.254/latest/meta-data",
        "http://[fd00:ec2::254]/latest/meta-data",
        "http://10.0.0.1/admin",
        "http://localhost:{port}/admin",
    ] {
        let chain = Chain::to(target).await;
        let error = chain
            .get(
                "/start",
                RedirectPolicy::Limited(5),
                TargetFilter::Requested,
            )
            .await
            .expect_err(target);
        assert!(
            matches!(error, HttpClientError::PrivateTarget { .. }),
            "{target}: {error}"
        );
        assert_settled(&error);
        assert_eq!(chain.hits(), (1, 0), "{target}");
    }
}

#[tokio::test]
async fn a_hop_rejected_by_the_setting_alone_reports_the_upstream() {
    let chain = Chain::to("http://127.0.0.1:{port}/admin").await;
    let error = chain
        .get(
            "/start",
            RedirectPolicy::Limited(5),
            TargetFilter::Configured,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, HttpClientError::PrivateUpstream { .. }),
        "{error}"
    );
    assert_settled(&error);
    assert_eq!(chain.hits(), (1, 0));
}

#[tokio::test]
async fn named_hops_are_followed_up_to_the_limit() {
    let chain = Chain::to("http://public.test:{port}/admin").await;
    let response = chain
        .get(
            "/start",
            RedirectPolicy::Limited(2),
            TargetFilter::Requested,
        )
        .await
        .unwrap();
    assert_eq!((response.status(), chain.hits()), (StatusCode::OK, (1, 1)));

    let chain = Chain::to("http://public.test:{port}/admin").await;
    let error = chain
        .get(
            "/start",
            RedirectPolicy::Limited(1),
            TargetFilter::Requested,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, HttpClientError::Transfer { .. }), "{error}");
    assert_eq!(chain.landed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unfollowed_internal_location_is_returned_to_the_caller() {
    let chain = Chain::to("http://127.0.0.1:{port}/admin").await;
    let response = chain
        .get("/hop", RedirectPolicy::None, TargetFilter::Requested)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(chain.hits(), (0, 0));
}
