//! 转发上传的票据申请送达 owner、回复却没回到接入节点：接入节点按 nonce 归还票据，
//! owner 不留下要等满载淘汰的孤儿票据。

use crate::scripted::plugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use bytes::Bytes;
use kxed_core::testing::PluginHarness;
use kxed_core::Reject;
use kxed_livecell::UploadCredentials;
use kxed_plugin_livecell::mesh::{
    InstalledLivecellMesh, LivecellMesh, MeshAskError, MeshAskFuture, MeshInbound, OwnerId,
    PinnedTag,
};
use kxed_plugin_livecell::{LivecellInbound, Viewer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::watch;
use tower::ServiceExt;

const ACCESS: (PinnedTag, OwnerId) = ([0x31; 8], OwnerId::new(21));
const OWNER: (PinnedTag, OwnerId) = ([0x32; 8], OwnerId::new(22));

/// 每条 ask 都先交给 owner 执行，再对调用方回 Timeout：owner 已执行而回复在途丢失。
struct LossyMesh {
    local: (PinnedTag, OwnerId),
    owner: OnceLock<Arc<LivecellInbound>>,
    delivered: AtomicUsize,
    membership: watch::Sender<u64>,
}

impl LossyMesh {
    fn new(local: (PinnedTag, OwnerId)) -> Arc<Self> {
        Arc::new(Self {
            local,
            owner: OnceLock::new(),
            delivered: AtomicUsize::new(0),
            membership: watch::channel(1).0,
        })
    }
}

impl LivecellMesh for LossyMesh {
    fn local_owner(&self) -> OwnerId {
        self.local.1
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        self.local.0
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        vec![ACCESS.1, OWNER.1]
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        vec![ACCESS, OWNER]
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn is_cluster_configured(&self) -> bool {
        true
    }

    fn is_cluster_observed(&self) -> bool {
        true
    }

    fn accepts_public_connections(&self) -> bool {
        true
    }

    fn tell(&self, _target: OwnerId, _header: Bytes, _payload: Bytes) -> Result<(), Reject> {
        Err(Reject::NoRoute)
    }

    fn ask(
        &self,
        _target: OwnerId,
        header: Bytes,
        payload: Bytes,
        _timeout: Duration,
    ) -> MeshAskFuture {
        let owner = self.owner.get().cloned();
        if owner.is_some() {
            self.delivered.fetch_add(1, Ordering::SeqCst);
        }
        let source = self.local.1;
        Box::pin(async move {
            if let Some(owner) = owner {
                let _ = owner
                    .on_ask_parts(MeshInbound::new(Some(source), header, payload))
                    .await;
            }
            Err(MeshAskError::Timeout)
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ticket_whose_grant_was_lost_in_transit_is_released_by_its_nonce() {
    let owner_plugin = plugin();
    let owner_runtime = owner_plugin.runtime();
    let mut owner = PluginHarness::new()
        .config_override("livecell.forward.max_pending_uploads", json!(1))
        .state(InstalledLivecellMesh::new(LossyMesh::new(OWNER)))
        .plugin(owner_plugin)
        .boot()
        .await
        .expect("boot the owner");
    let inbound = owner.require_state::<LivecellInbound>().unwrap();
    let page = owner_runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount the probe page on the owner");

    let access_mesh = LossyMesh::new(ACCESS);
    assert!(access_mesh.owner.set(inbound).is_ok());
    let mut access = PluginHarness::new()
        .state(InstalledLivecellMesh::new(access_mesh.clone()))
        .plugin(plugin())
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot the access node");
    let request = Request::post("/_livecell/upload")
        .header("x-kxed-page", &page.page)
        .header("x-kxed-connection", &page.connection)
        .header("x-kxed-csrf", &page.csrf)
        .header("x-kxed-revision", page.revision.to_string())
        .header("x-kxed-upload-field", "field%3Afile")
        .header("x-kxed-upload-name", "a.txt")
        .header(header::CONTENT_LENGTH, "3")
        .body(Body::from("abc"))
        .unwrap();
    let response = access.http().unwrap().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(access_mesh.delivered.load(Ordering::SeqCst) >= 1);

    let credentials = UploadCredentials {
        page: page.page.clone(),
        connection: page.connection.clone(),
        csrf: page.csrf.clone(),
        revision: page.revision,
        field: "field:file".to_string(),
        name: "b.txt".to_string(),
        content_type: "text/plain".to_string(),
    };
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        match owner_runtime
            .upload_authorize(&credentials, &Viewer::anonymous(), 3)
            .await
        {
            Ok(ticket) => {
                owner_runtime.upload_release(ticket);
                break;
            }
            Err(error) => assert!(
                tokio::time::Instant::now() < deadline,
                "the owner still holds the orphaned ticket: {error:?}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(access_mesh.delivered.load(Ordering::SeqCst) >= 2);

    access.shutdown().await.expect("shutdown the access node");
    owner.shutdown().await.expect("shutdown the owner");
}
