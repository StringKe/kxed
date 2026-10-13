use super::bypass::{Bypass, BYPASS_COOKIE};
use super::*;
use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, COOKIE, LOCATION, SET_COOKIE};
use axum::http::HeaderMap;
use axum::routing::get;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::TaskSettings;
use tower_service::Service as _;

const SECRET: &str = "open-sesame-0123456789";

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
    let gate = MaintenanceGate::spawn(Some(service.clone()), page.map(Arc::new));
    layer(router, gate.expect("a TaskService gives a gate"))
}

fn down(retry_after_secs: Option<u32>, message: Option<&str>) -> Maintenance {
    Maintenance {
        retry_after_secs,
        secret: Some(SECRET.to_owned()),
        message: message.map(str::to_owned),
    }
}

#[test]
fn only_the_secret_path_opens_and_only_its_cookie_admits() {
    let bypass = Bypass::new(SECRET);
    assert!(bypass.opens(&format!("{BYPASS_PREFIX}{SECRET}")));
    for path in [
        BYPASS_PREFIX.to_owned(),
        format!("{BYPASS_PREFIX}{SECRET}x"),
        format!("{BYPASS_PREFIX}{SECRET}/"),
        format!("/{SECRET}"),
    ] {
        assert!(!bypass.opens(&path), "{path}");
    }
    let granted = bypass.grant();
    assert_eq!(granted.status(), StatusCode::FOUND);
    assert_eq!(granted.headers()[LOCATION], "/");
    let set_cookie = granted.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(!set_cookie.contains(SECRET), "{set_cookie}");
    let pair = set_cookie.split(';').next().unwrap();
    let headers = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, HeaderValue::from_str(value).unwrap());
        headers
    };
    assert!(bypass.admits(&headers(pair)));
    assert!(bypass.admits(&headers(&format!("theme=dark; {pair}; lang=en"))));
    let other = Bypass::new("another-secret-0123456789");
    assert!(!other.admits(&headers(pair)));
    for forged in [
        "",
        "kxed_maintenance=",
        "kxed_maintenance=zz",
        "kxed_maintenance",
    ] {
        assert!(!bypass.admits(&headers(forged)), "{forged}");
    }
    let renamed = pair.replacen(BYPASS_COOKIE, "other", 1);
    assert!(!bypass.admits(&headers(&renamed)));
}

#[test]
fn secrets_must_be_long_url_safe_words() {
    assert_eq!(check_secret(SECRET), Ok(()));
    assert_eq!(check_secret(&"a".repeat(bypass::MAX_SECRET_BYTES)), Ok(()));
    let short = "a".repeat(bypass::MIN_SECRET_BYTES - 1);
    let long = "a".repeat(bypass::MAX_SECRET_BYTES + 1);
    for refused in [
        short.as_str(),
        long.as_str(),
        "open sesame 0123456789",
        "open/sesame/0123456789",
        "ÖffneDichSesam0123456",
    ] {
        let error = check_secret(refused).unwrap_err();
        assert!(error.contains("--secret"), "{refused}: {error}");
    }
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
    assert!(page.headers()[CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    assert_eq!(body(page).await, "<h1>Upgrading the database</h1>");
    service.shutdown().await.unwrap();
}
