//! 外来 page 的三段式上传：handler 在本机执行，owner 的结论原样到达浏览器。

#![cfg(feature = "livecell")]

use super::support::{
    config_with, get_metrics, metric_value, peer_fabric, peer_fabric_with, peer_tag, request,
    start_app, upload_request, ScriptedOwner,
};
use super::ForwardPage;
use kxed::plugins::livecell::{LiveError, LivecellPlugin, UploadHandler, UploadedFile};
use std::sync::{Arc, Mutex};

fn plugin_with_upload_handler(handler: UploadHandler) -> LivecellPlugin {
    LivecellPlugin::new()
        .page("/forward", || ForwardPage)
        .unwrap()
        .with_upload_handler(handler)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_upload_runs_the_handler_locally_and_commits_with_the_owner() {
    let writes: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let peer = peer_fabric(0xBEEF).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let handler_writes = writes.clone();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin_with_upload_handler(UploadHandler::new(move |request| {
            let writes = handler_writes.clone();
            async move {
                writes.lock().unwrap().push(request.name.clone());
                Ok(UploadedFile {
                    token: "shared/object".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        })),
    )
    .await;

    let foreign_page = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let body = "png-bytes";
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let response = loop {
        let response = request(running.http, &upload_request(&foreign_page, body)).await;
        if response.status == 200 {
            break response;
        }
        assert_eq!(response.status, 503, "unconverged cluster stays retryable");
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert!(
        response.body.contains("\"token\":\"shared/object\""),
        "{}",
        response.body
    );
    assert_eq!(*writes.lock().unwrap(), vec!["avatar.png".to_string()]);
    let metrics = get_metrics(running.http).await;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_forward_total{operation=\"upload_auth\",outcome=\"ok\"}"
        ) >= Some(1)
    );
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_forward_total{operation=\"upload_commit\",outcome=\"ok\"}"
        ) >= Some(1)
    );
    running.shutdown().await.unwrap();
}
/// owner 对 UploadCommit 的 409 是终局结论：接入节点吞掉它会把一次失败的提交
/// 报成 200，浏览器据此认为文件已入库。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_non_200_upload_commit_verdict_reaches_the_client() {
    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let handler = ScriptedOwner::new().with_reply(
        "UploadCommit",
        r#"{"Inline":{"http_status":409,"session":null}}"#,
        r#"{"error":"revision"}"#,
    );
    let peer = peer_fabric_with(0xBEEF + 9, handler.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let handler_calls = calls.clone();
    let discarded: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = discarded.clone();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin_with_upload_handler(
            UploadHandler::new(move |request| {
                let calls = handler_calls.clone();
                async move {
                    calls.lock().unwrap().push(request.name.clone());
                    Ok(UploadedFile {
                        token: "shared/object".to_string(),
                        name: request.name,
                        content_type: request.content_type,
                        size: request.bytes.len() as u64,
                    })
                }
            })
            .on_discard(move |file, _viewer| {
                sink.lock().unwrap().push(file.token);
                async { Ok(()) }
            }),
        ),
    )
    .await;

    let foreign_page = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let response = loop {
        let response = request(running.http, &upload_request(&foreign_page, "png-bytes")).await;
        if response.status != 503 {
            break response;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert_eq!(response.status, 409, "{}", response.body);
    assert!(response.body.starts_with('{'), "{}", response.body);
    assert_eq!(calls.lock().unwrap().len(), 1, "handler runs exactly once");
    assert_eq!(handler.count("UploadCommit"), 1);
    // 浏览器没拿到 200，共享存储里的这份文件没有任何引用方，必须交回 handler 删除。
    // cleanup 先发 release 再交回删除：见到删除即可判定提交的这次有没有 release。
    eventually(|| *discarded.lock().unwrap() == vec!["shared/object".to_string()]).await;
    assert!(
        !last_ticket_released(&handler),
        "commit already took the ticket"
    );
    running.shutdown().await.unwrap();
}

/// handler 失败时 owner 上的票据还没被 commit 消费：接入节点必须发 UploadRelease
/// 归还名额，否则 owner 的 max_pending_uploads 要等 TTL 才让出。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_foreign_upload_releases_the_owner_ticket() {
    let handler = ScriptedOwner::new();
    let peer = peer_fabric_with(0xBEEF + 10, handler.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin_with_upload_handler(UploadHandler::new(|_request| async {
            Err(LiveError::invalid("shared storage offline"))
        })),
    )
    .await;

    let foreign_page = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let response = loop {
        let response = request(running.http, &upload_request(&foreign_page, "png-bytes")).await;
        if response.status != 503 {
            break response;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert_eq!(response.status, 422, "{}", response.body);
    assert_eq!(handler.count("UploadCommit"), 0);
    eventually(|| last_ticket_released(&handler)).await;
    running.shutdown().await.unwrap();
}

/// 收敛前回 503 的尝试可能已在 owner 上签过票据并按各自的 nonce 归还；
/// 只看最后一次尝试（拿到终局结论的那次）的 nonce 有没有被 release。
fn last_ticket_released(owner: &ScriptedOwner) -> bool {
    let nonce = |payload: &bytes::Bytes| {
        serde_json::from_slice::<serde_json::Value>(payload).unwrap()["nonce"].clone()
    };
    let seen = owner.seen.lock().unwrap();
    let (_, auth) = seen
        .iter()
        .rev()
        .find(|(op, _)| *op == "UploadAuth")
        .expect("the upload was authorized");
    seen.iter()
        .any(|(op, payload)| *op == "UploadRelease" && nonce(payload) == nonce(auth))
}

async fn eventually(mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition never held"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}
