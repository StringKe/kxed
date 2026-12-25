//! `upload.begin` 与 `UploadRef`：令牌只有签发者能再次使用，别的用户的令牌被拒。

use crate::support::{as_user, body_json, boot, post};
use kxed_core::http::{HeaderMap, Router, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, Identity};
use kxed_runtime::procedure::{Begin, ProcedurePlugin, UploadService, UploadTicket};
use std::sync::Arc;

/// 令牌是 `<subject>:<name>`：只有签发者能再次使用。
struct TestUploads;

impl UploadService for TestUploads {
    fn accepts(&self, token: &str, who: &Identity) -> bool {
        token
            .split_once(':')
            .is_some_and(|(subject, _)| subject == who.subject())
    }

    fn begin<'a>(&'a self, who: &'a Identity, name: &'a str, _size: u64) -> Begin<'a> {
        Box::pin(async move {
            Ok(UploadTicket {
                url: format!("https://uploads.example.com/{name}"),
                token: format!("{}:{name}", who.subject()),
            })
        })
    }
}

async fn boot_with_uploads() -> kxed_core::testing::RunningPluginHarness {
    PluginHarness::new()
        .config_override("rpc.min_api_version", 1)
        .state::<Arc<dyn UploadService>>(Arc::new(TestUploads))
        .plugin(ProcedurePlugin::new().with_api_version(1))
        .boot_http(Router::new(), None)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_ticket_from_upload_begin_is_accepted_only_for_the_caller_who_bought_it() {
    let mut running = boot_with_uploads().await;
    let app = running.app_state();
    let ann = as_user(running.http().unwrap(), app.clone(), "ann");
    let (status, _, body) = post(
        &ann,
        "upload.begin",
        &[],
        r#"{"name":"avatar.png","size":1024}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ticket: UploadTicket = serde_json::from_str(&body).unwrap();
    assert_eq!(ticket.token, "ann:avatar.png");

    let accepted = post(
        &ann,
        "test.attach",
        &[],
        &serde_json::json!({ "file": ticket.token }).to_string(),
    )
    .await;
    assert_eq!(accepted.0, StatusCode::OK, "{}", accepted.2);
    assert_eq!(
        serde_json::from_str::<String>(&accepted.2).unwrap(),
        "ann:avatar.png"
    );

    let bob = as_user(running.http().unwrap(), app, "bob");
    let refused = post(
        &bob,
        "test.attach",
        &[],
        &serde_json::json!({ "file": ticket.token }).to_string(),
    )
    .await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    assert_eq!(body_json(&refused)["error"], "rpc_invalid_upload");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn upload_begin_without_a_registered_service_says_so() {
    let mut running = boot(1, 1).await;
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = post(&ann, "upload.begin", &[], r#"{"name":"a","size":1}"#).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(
        body_json(&(status, HeaderMap::new(), body))["error"],
        "rpc_upload_verifier_not_registered"
    );
    running.shutdown().await.unwrap();
}

#[allow(dead_code)]
fn _assert_error_is_not_found(error: AppErr) -> bool {
    error.status() == StatusCode::NOT_FOUND
}
