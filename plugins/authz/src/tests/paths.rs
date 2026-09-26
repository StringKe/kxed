use super::support::{boot, repository, request, response, Harness};
use crate::{AuthorizationError, AuthorizationService};
use axum::http::{Method, StatusCode};
use kxed_core::{GuardName, Identity};
use tower::ServiceExt;

const ALICE: Option<(&str, Option<&str>)> = Some(("alice", Some("tenant-a")));

async fn get(
    harness: &Harness,
    path: &str,
    identity: Option<(&str, Option<&str>)>,
) -> (StatusCode, String) {
    let request = request(Method::GET, path, identity);
    response(harness.http.clone().oneshot(request).await.unwrap()).await
}

fn alice() -> Identity {
    let guard = GuardName::new("user").unwrap();
    Identity::new(guard, "alice", "test")
        .unwrap()
        .with_tenant("tenant-a")
        .unwrap()
}

/// 路由参数与静态文件都按解码后的路径取值，public/protected 与 deny 必须按同一形式裁决。
#[tokio::test]
async fn percent_encoded_paths_are_decided_like_the_handler_sees_them() {
    let mut harness = boot(repository()).await;

    assert_eq!(
        get(&harness, "/files/%70rivate/report.pdf", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&harness, "/files/notes.txt", None).await,
        (StatusCode::OK, "notes.txt".into())
    );
    assert_eq!(
        get(&harness, "/files/%E6%96%87", None).await,
        (StatusCode::OK, "文".into())
    );

    assert_eq!(
        get(&harness, "/docs/%73ecret/plan", ALICE).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&harness, "/docs/guide", ALICE).await,
        (StatusCode::OK, "guide".into())
    );
    assert_eq!(
        get(&harness, "/docs/%E6%96%87%E4%BB%B6", ALICE).await,
        (StatusCode::OK, "文件".into())
    );
    harness.manager.shutdown().await.unwrap();
}

/// prefix 规则的边界落在多字节字符中间时，匹配只能给出拒绝，不能让请求 task panic。
#[tokio::test]
async fn non_ascii_objects_are_matched_without_panicking() {
    let mut harness = boot(repository()).await;
    let service = harness
        .manager
        .app_state()
        .require::<AuthorizationService>()
        .unwrap();
    assert_eq!(
        service.authorize(&alice(), "/docsé", "GET").await,
        Ok(false)
    );
    assert_eq!(
        service.authorize(&alice(), "/docs/é", "GET").await,
        Ok(true)
    );
    assert_eq!(
        get(&harness, "/docsé", ALICE).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&harness, "/docs%C3%A9", ALICE).await.0,
        StatusCode::FORBIDDEN
    );
    harness.manager.shutdown().await.unwrap();
}

/// 解码会改变分段的路径无法和 handler 取得一致解释，在裁决前拒绝。
#[tokio::test]
async fn paths_that_change_segments_when_decoded_are_rejected() {
    let mut harness = boot(repository()).await;
    for (path, identity) in [
        ("/files/%2e%2e/private/report.pdf", None),
        ("/files//private/report.pdf", None),
        ("/files/./private/report.pdf", None),
        ("/files/private%2Freport.pdf", None),
        ("/files/%zz", None),
        ("/files/%C3", None),
        ("/docs//secret/plan", ALICE),
        ("/docs/a/../secret/plan", ALICE),
        ("/docs/secret%2fplan", ALICE),
    ] {
        assert_eq!(
            get(&harness, path, identity).await.0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
    harness.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn service_decides_percent_encoded_objects_in_decoded_form() {
    let mut harness = boot(repository()).await;
    let service = harness
        .manager
        .app_state()
        .require::<AuthorizationService>()
        .unwrap();
    let alice = alice();

    assert!(!service.is_public_path("/files/%70rivate/report.pdf"));
    assert!(!service.is_public_path("/files//private/report.pdf"));
    assert!(service.is_public_path("/files/notes.txt"));
    assert_eq!(
        service
            .authorize(&alice, "/docs/%73ecret/plan", "GET")
            .await,
        Ok(false)
    );
    assert_eq!(
        service.authorize(&alice, "/docs/guide", "GET").await,
        Ok(true)
    );
    assert_eq!(
        service
            .authorize(&alice, "/docs/secret%2Fplan", "GET")
            .await,
        Err(AuthorizationError::InvalidRequest)
    );
    harness.manager.shutdown().await.unwrap();
}
