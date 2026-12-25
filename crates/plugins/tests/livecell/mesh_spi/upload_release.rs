//! 转发上传的票据申请送达 owner、回复却没回到接入节点：接入节点按 nonce 归还票据，owner 不留下要等满载淘汰的孤儿票据。

use crate::scripted::plugin;
use bytes::Bytes;
use kxed_core::Reject;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LiveError, UploadCredentials};
use kxed_plugins::livecell::mesh::{
    InstalledLivecellMesh, LivecellMesh, MeshAskError, MeshAskFuture, MeshInbound, OwnerId,
    PinnedTag,
};
use kxed_plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellInbound, RenderCtx, RenderSsr,
    UploadHandler, UploadedFile, Viewer,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::watch;

const ACCESS: (PinnedTag, OwnerId) = ([0x31; 8], OwnerId::new(21));
const OWNER: (PinnedTag, OwnerId) = ([0x32; 8], OwnerId::new(22));

/// 每条 ask 都先交给 owner 执行。`lossy` 时对调用方回 Timeout：owner 已执行而回复在途丢失。
pub(crate) struct LossyMesh {
    lossy: bool,
    local: (PinnedTag, OwnerId),
    owner: OnceLock<Arc<LivecellInbound>>,
    delivered: AtomicUsize,
    membership: watch::Sender<u64>,
}

impl LossyMesh {
    fn new(local: (PinnedTag, OwnerId)) -> Arc<Self> {
        Self::build(local, true)
    }

    fn build(local: (PinnedTag, OwnerId), lossy: bool) -> Arc<Self> {
        Arc::new(Self {
            lossy,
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
        let lossy = self.lossy;
        Box::pin(async move {
            if let Some(owner) = owner {
                let reply = owner
                    .on_ask_parts(MeshInbound::new(Some(source), header, payload))
                    .await;
                if let (false, Ok(reply)) = (lossy, reply) {
                    return Ok(reply);
                }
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
        .boot_http(kxed_core::http::Router::new(), None)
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
    let response = access.http().unwrap().call_oneshot(request).await;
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

/// 渲染出一个开启了转存的字段 `body`。
struct Editor;

impl LiveComponent for Editor {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        kxed_livecell::store::rendered::import_upload("field:body");
        "editor"
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forwarded_import_is_granted_only_for_a_field_the_owner_rendered_for_it() {
    let owner_plugin = plugin();
    let owner_runtime = owner_plugin.runtime();
    owner_runtime.page("/editor", || Editor).unwrap();
    let mut owner = PluginHarness::new()
        .state(InstalledLivecellMesh::new(LossyMesh::new(OWNER)))
        .plugin(owner_plugin)
        .boot()
        .await
        .expect("boot the owner");
    let inbound = owner.require_state::<LivecellInbound>().unwrap();
    let page = owner_runtime
        .mount("/editor", None, Viewer::anonymous())
        .await
        .expect("mount the editor page on the owner");

    let access_mesh = LossyMesh::build(ACCESS, false);
    assert!(access_mesh.owner.set(inbound).is_ok());
    let handler = UploadHandler::new(|_| async { Err(LiveError::internal("not an upload")) })
        .on_import(|request| async move {
            Ok(UploadedFile {
                token: "images/a.png".to_string(),
                name: request.field,
                content_type: "image/png".to_string(),
                size: 1,
            })
        });
    let mut access = PluginHarness::new()
        .state(InstalledLivecellMesh::new(access_mesh))
        .plugin(plugin().with_upload_handler(handler))
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot the access node");
    let router = access.http().unwrap();

    for (field, status) in [
        ("field%3Aother", StatusCode::FORBIDDEN),
        ("field%3Abody", StatusCode::OK),
    ] {
        let body = r#"{"url":"https://img.example/a.png"}"#;
        let request = Request::post("/_livecell/upload/import")
            .header("x-kxed-page", &page.page)
            .header("x-kxed-connection", &page.connection)
            .header("x-kxed-csrf", &page.csrf)
            .header("x-kxed-revision", page.revision.to_string())
            .header("x-kxed-upload-field", field)
            .header(header::CONTENT_LENGTH, body.len().to_string())
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().call_oneshot(request).await;
        assert_eq!(response.status(), status, "{field}");
    }

    access.shutdown().await.expect("shutdown the access node");
    owner.shutdown().await.expect("shutdown the owner");
}
