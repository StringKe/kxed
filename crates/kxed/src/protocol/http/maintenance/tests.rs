use super::bypass::{
    BYPASS_COOKIE, Bypass, FAILED_OPEN_WINDOW, MAX_FAILED_OPENS, MAX_FAILED_SOURCES,
};
use super::*;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::HeaderMap;
use axum::http::header::{CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE};
use axum::routing::get;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::TaskSettings;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use tower_service::Service as _;

const SECRET: &str = "open-sesame-0123456789-0123456789";

async fn send(router: &mut AxumRouter, path: &str, cookie: Option<&str>) -> Response {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    let request = request.body(Body::empty()).unwrap();
    router.call(request).await.unwrap()
}

async fn body(response: Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// gate 每秒刷新一次，状态写入后要等下一次刷新才可见。
async fn until_status(router: &mut AxumRouter, path: &str, expected: StatusCode) {
    let settled = tokio::time::timeout(EVENT_LIMIT, async {
        while send(router, path, None).await.status() != expected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    settled
        .await
        .unwrap_or_else(|_| panic!("{path} did not answer {expected} within EVENT_LIMIT"));
}

/// gate 只持有 service 的弱引用，与 Transport 读 App state 时一样，由调用方保持 service 存活。
fn guarded(service: &Arc<TaskService>, page: Option<MaintenancePage>) -> AxumRouter {
    let router = AxumRouter::new().route("/hello", get(|| async { "hello" }));
    let page = page.map(Arc::new);
    let gate = MaintenanceGate::spawn(
        Some(service.clone()),
        page,
        true,
        BYPASS_COOKIE.to_owned(),
        Sources::default(),
    );
    layer(router, gate.expect("a TaskService gives a gate"))
}

fn down(retry_after_secs: Option<u32>, message: Option<&str>) -> Maintenance {
    let mut maintenance = Maintenance::new().with_bypass_secret(SECRET).unwrap();
    if let Some(secs) = retry_after_secs {
        maintenance = maintenance.with_retry_after(secs);
    }
    if let Some(message) = message {
        maintenance = maintenance.with_message(message);
    }
    maintenance
}

fn bypass(secret: &str, secure: bool) -> Bypass {
    let digest = Maintenance::new()
        .with_bypass_secret(secret)
        .unwrap()
        .bypass_digest()
        .unwrap();
    Bypass::new(digest, secure)
}

fn ip(value: &str) -> Option<IpAddr> {
    Some(value.parse().unwrap())
}

#[test]
fn only_the_secret_path_opens_and_only_its_cookie_admits() {
    let bypass = bypass(SECRET, true);
    let Open::Granted(token) = bypass.opens(&format!("{BYPASS_PREFIX}{SECRET}"), None) else {
        panic!("the secret path opens");
    };
    for path in [
        BYPASS_PREFIX.to_owned(),
        format!("{BYPASS_PREFIX}{SECRET}x"),
        format!("{BYPASS_PREFIX}{SECRET}/"),
    ] {
        assert_eq!(bypass.opens(&path, None), Open::Refused, "{path}");
    }
    assert_eq!(bypass.opens(&format!("/{SECRET}"), None), Open::NotEntry);
    let granted = bypass.grant(token);
    assert_eq!(granted.status(), StatusCode::FOUND);
    assert_eq!(granted.headers()[LOCATION], "/");
    let set_cookie = granted.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.ends_with("; Secure"), "{set_cookie}");
    assert!(!set_cookie.contains(SECRET), "{set_cookie}");
    let pair = set_cookie.split(';').next().unwrap();
    let headers = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, HeaderValue::from_str(value).unwrap());
        headers
    };
    assert!(bypass.admits(&headers(pair)));
    assert!(bypass.admits(&headers(&format!("theme=dark; {pair}; lang=en"))));
    let other = bypass_for_other_secret();
    assert!(!other.admits(&headers(pair)));
    // 控制行里的 digest 本身当 cookie 用不了：cookie 要的是它的原像。
    let digest = blake3::hash(&token).to_hex();
    let stolen = format!("{BYPASS_COOKIE}={digest}");
    for forged in [
        "",
        "kxed_maintenance=",
        "kxed_maintenance=zz",
        "kxed_maintenance",
        stolen.as_str(),
    ] {
        assert!(!bypass.admits(&headers(forged)), "{forged}");
    }
    let renamed = pair.replacen(BYPASS_COOKIE, "other", 1);
    assert!(!bypass.admits(&headers(&renamed)));
}

fn bypass_for_other_secret() -> Bypass {
    bypass("another-secret-0123456789-0123456789", true)
}

/// `app.url` 写明 `http://` 的本地开发不加 `Secure`，否则浏览器在 http 上收不下 cookie。
#[test]
fn the_cookie_drops_secure_only_for_a_plain_http_app_url() {
    let plain = bypass(SECRET, false);
    let Open::Granted(token) = plain.opens(&format!("{BYPASS_PREFIX}{SECRET}"), None) else {
        panic!("the secret path opens");
    };
    let granted = plain.grant(token);
    let set_cookie = granted.headers()[SET_COOKIE].to_str().unwrap();
    assert!(!set_cookie.contains("Secure"), "{set_cookie}");
}

/// 一个来源的错误口令满额后只有这个来源（IPv6 按 /64）的入口回 429，正确口令也不例外，`Retry-After` 不超过窗口；
/// 别的来源的正确口令照常放行，入口之外的请求不受影响。
#[test]
fn wrong_secrets_throttle_only_their_own_source_for_the_window() {
    let bypass = bypass(SECRET, true);
    let wrong = format!("{BYPASS_PREFIX}not-the-secret");
    let right = format!("{BYPASS_PREFIX}{SECRET}");
    let scanner = ip("2001:db8:1:2::7");
    for _ in 0..MAX_FAILED_OPENS {
        assert_eq!(bypass.opens(&wrong, scanner), Open::Refused);
    }
    for (path, source) in [(&wrong, scanner), (&right, ip("2001:db8:1:2::9"))] {
        let Open::Throttled(wait) = bypass.opens(path, source) else {
            panic!("{path} from {source:?} is throttled");
        };
        assert!(wait <= FAILED_OPEN_WINDOW, "{wait:?}");
    }
    assert!(matches!(
        bypass.opens(&right, ip("192.0.2.1")),
        Open::Granted(_)
    ));
    assert!(matches!(bypass.opens(&right, None), Open::Granted(_)));
    assert_eq!(bypass.opens("/hello", scanner), Open::NotEntry);
    let response = throttled(Duration::from_millis(1500));
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()[RETRY_AFTER], "2");
}

/// 计数表记满来源后，没记下的来源到窗口结束回 429 且不进表，表因此有界；已记下、还没满额的来源照常比对口令，错满额的来源再多也锁不住它们。
#[test]
fn a_full_source_table_refuses_only_new_sources() {
    let bypass = bypass(SECRET, true);
    let wrong = format!("{BYPASS_PREFIX}not-the-secret");
    let right = format!("{BYPASS_PREFIX}{SECRET}");
    let operator = ip("192.0.2.1");
    assert_eq!(bypass.opens(&wrong, operator), Open::Refused);
    for index in 1..MAX_FAILED_SOURCES as u32 {
        let source = Some(IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + index)));
        for _ in 0..MAX_FAILED_OPENS {
            assert_eq!(bypass.opens(&wrong, source), Open::Refused);
        }
    }
    for path in [&wrong, &right] {
        let Open::Throttled(_) = bypass.opens(path, ip("192.0.2.2")) else {
            panic!("{path} from a new source is throttled once the table is full");
        };
    }
    assert_eq!(bypass.opens(&wrong, operator), Open::Refused);
    assert!(matches!(bypass.opens(&right, operator), Open::Granted(_)));
}

fn request(peer: &str, forwarded_for: Option<&str>) -> Request {
    let mut request = Request::builder().uri(BYPASS_PREFIX);
    if let Some(chain) = forwarded_for {
        request = request.header("x-forwarded-for", chain);
    }
    let mut request = request.body(Body::empty()).unwrap();
    let peer: SocketAddr = peer.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    request
}

/// 来源与 SecurityPlugin 写进请求的 `ClientIp` 同一结论：没有 `forwarded_headers` 时是连接对端，有时只采信可信代理写的转发头，对端不在可信网段时忽略转发头。
#[test]
fn the_source_follows_the_trusted_proxy_rules() {
    let peer = Sources::default();
    assert_eq!(
        peer.of(&request("10.0.0.5:80", Some("203.0.113.7"))),
        ip("10.0.0.5")
    );
    let proxied = Sources::forwarded_through(vec!["10.0.0.0/8".parse().unwrap()]);
    let chain = Some("6.6.6.6, 203.0.113.7, 10.0.0.9");
    assert_eq!(
        proxied.of(&request("10.0.0.5:80", chain)),
        ip("203.0.113.7")
    );
    assert_eq!(
        proxied.of(&request("198.51.100.4:80", chain)),
        ip("198.51.100.4")
    );
    assert_eq!(proxied.of(&request("10.0.0.5:80", None)), ip("10.0.0.5"));
    let single = Sources::forwarded_through(Vec::new());
    assert_eq!(single.of(&request("10.0.0.5:80", chain)), ip("10.0.0.9"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_follows_the_shared_state_and_lets_the_secret_through() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    let mut router = guarded(&service, None);
    assert_eq!(
        send(&mut router, "/hello", None).await.status(),
        StatusCode::OK
    );
    let bypass_path = format!("{BYPASS_PREFIX}{SECRET}");
    assert_eq!(
        send(&mut router, &bypass_path, None).await.status(),
        StatusCode::NOT_FOUND
    );

    service
        .set_maintenance(Some(down(None, None)))
        .await
        .unwrap();
    until_status(&mut router, "/hello", StatusCode::SERVICE_UNAVAILABLE).await;
    let refused = send(&mut router, "/missing", None).await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        refused.headers()[RETRY_AFTER],
        DEFAULT_RETRY_SECS.to_string().as_str()
    );
    let refused: serde_json::Value = serde_json::from_str(&body(refused).await).unwrap();
    assert_eq!(refused["error"], MAINTENANCE_CODE);
    assert_eq!(refused["message"], DEFAULT_MESSAGE);
    let wrong = format!("{BYPASS_PREFIX}not-the-secret-0123456789");
    assert_eq!(
        send(&mut router, &wrong, None).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let granted = send(&mut router, &bypass_path, None).await;
    assert_eq!(granted.status(), StatusCode::FOUND);
    let set_cookie = granted.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let cookie = set_cookie.split(';').next().unwrap();
    let admitted = send(&mut router, "/hello", Some(cookie)).await;
    assert_eq!(admitted.status(), StatusCode::OK);
    assert_eq!(body(admitted).await, "hello");

    service.set_maintenance(None).await.unwrap();
    until_status(&mut router, "/hello", StatusCode::OK).await;
    service.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_maintenance_page_keeps_503_and_retry_after() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    let page: Arc<PageFn> = Arc::new(|message| {
        let text = format!("<h1>{}</h1>", message.unwrap_or("Down"));
        (StatusCode::OK, axum::response::Html(text)).into_response()
    });
    let mut router = guarded(&service, Some(MaintenancePage(page)));
    let maintenance = down(Some(120), Some("Upgrading the database"));
    service.set_maintenance(Some(maintenance)).await.unwrap();
    until_status(&mut router, "/hello", StatusCode::SERVICE_UNAVAILABLE).await;
    let page = send(&mut router, "/hello", None).await;
    assert_eq!(page.headers()[RETRY_AFTER], "120");
    assert!(
        page.headers()[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert_eq!(body(page).await, "<h1>Upgrading the database</h1>");
    service.shutdown().await.unwrap();
}

#[test]
fn prefixed_bypass_cookie_isolates_from_default_kxed_maintenance() {
    let digest = Maintenance::new()
        .with_bypass_secret(SECRET)
        .unwrap()
        .bypass_digest()
        .unwrap();
    let bypass = Bypass::with_cookie_name(digest, true, "acme_maintenance".to_owned());
    let Open::Granted(token) = bypass.opens(&format!("{BYPASS_PREFIX}{SECRET}"), None) else {
        panic!("secret path must open");
    };
    let granted = bypass.grant(token);
    let set_cookie = granted.headers()[SET_COOKIE].to_str().unwrap();
    assert!(set_cookie.starts_with("acme_maintenance="), "{set_cookie}");
    let pair = set_cookie.split(';').next().unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, HeaderValue::from_str(pair).unwrap());
    assert!(bypass.admits(&headers));
    let mut legacy = HeaderMap::new();
    legacy.insert(
        COOKIE,
        HeaderValue::from_str(&pair.replacen("acme_maintenance", BYPASS_COOKIE, 1)).unwrap(),
    );
    assert!(!bypass.admits(&legacy));
}
