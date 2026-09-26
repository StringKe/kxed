use super::support::{boot, repository, request, response};
use axum::http::{Method, StatusCode};
use tower::ServiceExt;

/// alice@tenant-a 以 GET 请求这两个对象时，请求元组的固定密钥 64 位 SipHash 相同（离线求得）。
const ALLOWED: &str = "/api/ea47e18ba21994c8";
const DENIED: &str = "/secret/3e484c4e24534c7f";

async fn status_sequence(paths: [&str; 2]) -> Vec<StatusCode> {
    let mut harness = boot(repository()).await;
    let mut statuses = Vec::new();
    for path in paths {
        let request = request(Method::GET, path, Some(("alice", Some("tenant-a"))));
        let result = harness.http.clone().oneshot(request).await.unwrap();
        statuses.push(response(result).await.0);
    }
    harness.manager.shutdown().await.unwrap();
    statuses
}

/// 缓存命中必须等价于同一请求，另一个请求的决定不能被复用。
#[tokio::test]
async fn decisions_are_not_shared_between_requests_with_colliding_hashes() {
    assert_eq!(
        status_sequence([ALLOWED, DENIED]).await,
        [StatusCode::OK, StatusCode::FORBIDDEN]
    );
    assert_eq!(
        status_sequence([DENIED, ALLOWED]).await,
        [StatusCode::FORBIDDEN, StatusCode::OK]
    );
}
