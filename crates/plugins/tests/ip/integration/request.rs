//! 提取器与 `require_country` 读取当前请求的 `ClientIp`：可信代理还原地址优先于连接对端，名单外与未查到国家回 403 `ip_country_denied`，未注册插件回 500。

use crate::support::{serving, ENTERPRISE};
use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{AppErrCode, ClientIp, RequestContext, StatusCode};
use kxed_plugins::client_meta::{require_country, IpInfo};
use std::net::SocketAddr;
use tower::ServiceExt;

async fn describe(info: IpInfo) -> String {
    format!("{:?}/{:?}/{:?}", info.country, info.region, info.asn)
}

async fn found(info: Option<IpInfo>) -> String {
    info.map_or("none".to_owned(), |info| info.country.unwrap_or_default())
}

fn routes() -> Router {
    Router::new()
        .route("/info", get(describe))
        .route("/found", get(found))
        .route(
            "/india",
            get(|| async { "ok" }).layer(require_country(&["in", "SE"])),
        )
}

async fn call(
    state: &AppState,
    path: &str,
    peer: &str,
    resolved: Option<&str>,
) -> (StatusCode, Option<String>, String) {
    let mut request = Request::get(path).body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("request", state.clone()));
    request
        .extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    if let Some(resolved) = resolved {
        request
            .extensions_mut()
            .insert(ClientIp(resolved.parse().unwrap()));
    }
    let response = routes().oneshot(request).await.unwrap();
    let status = response.status();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, code, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn the_extractor_reads_the_resolved_client_address() {
    let mut running = serving(ENTERPRISE).boot().await.unwrap();
    let state = running.app_state();
    let (status, _, body) = call(&state, "/info", "10.0.0.5:4000", Some("74.209.24.1")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, "Some(\"US\")/Some(\"NY\")/Some(14671)")
    );
    let (_, _, body) = call(&state, "/info", "81.2.69.170:4000", None).await;
    assert_eq!(
        body, "Some(\"GB\")/Some(\"ENG\")/None",
        "the peer is the fallback"
    );
    let (_, _, body) = call(&state, "/info", "127.0.0.1:4000", None).await;
    assert_eq!(body, "None/None/None");
    let (_, _, body) = call(&state, "/found", "127.0.0.1:4000", None).await;
    assert_eq!(body, "none", "Option<IpInfo> tells a missing record apart");
    let (_, _, body) = call(&state, "/found", "89.160.20.115:4000", None).await;
    assert_eq!(body, "SE");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn require_country_admits_listed_countries_and_denies_the_rest() {
    let mut running = serving(ENTERPRISE).boot().await.unwrap();
    let state = running.app_state();
    let denied = (StatusCode::FORBIDDEN, Some("ip_country_denied".to_owned()));
    let gate = |peer: &'static str| {
        let state = state.clone();
        async move {
            let (status, code, _) = call(&state, "/india", peer, None).await;
            (status, code)
        }
    };
    assert_eq!(
        gate("89.160.20.115:1").await,
        (StatusCode::OK, None),
        "codes are matched case-insensitively"
    );
    assert_eq!(gate("74.209.24.1:1").await, denied);
    assert_eq!(
        gate("127.0.0.1:1").await,
        denied,
        "an unknown country is denied"
    );
    let (status, code, _) = call(&state, "/india", "10.0.0.5:1", Some("89.160.20.115")).await;
    assert_eq!((status, code), (StatusCode::OK, None));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_gate_and_the_extractor_without_the_plugin_are_wiring_errors() {
    let missing = (
        StatusCode::INTERNAL_SERVER_ERROR,
        Some("state_not_registered".to_owned()),
    );
    for path in ["/india", "/info", "/found"] {
        let (status, code, _) = call(&AppState::default(), path, "89.160.20.115:1", None).await;
        assert_eq!((status, code), missing, "{path}");
    }
}

#[test]
#[should_panic(expected = "ISO 3166-1 alpha-2")]
fn a_malformed_country_code_is_rejected_when_the_routes_are_built() {
    let _ = require_country(&["IND"]);
}
