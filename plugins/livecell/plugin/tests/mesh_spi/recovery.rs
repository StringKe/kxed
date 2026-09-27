//! 重挂与下线相关的跨进程合同：Retire 只能摘除发起方 session 的 page，drain 与
//! 满载是可重试的暂时状态，drain 期的远端 attachment 全部回收且不再接纳新连接。

use crate::scripted::{plugin, ScriptedMesh};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use bytes::Bytes;
use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginResult, PluginShutdown};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LivecellRuntime, MountedPage};
use kxed_plugin_livecell::mesh::{MeshInbound, OwnerId};
use kxed_plugin_livecell::{LivecellForward, LivecellInbound, LivecellPlugin, Viewer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

pub(crate) const PEER: OwnerId = OwnerId::new(9);
const LOCAL: OwnerId = OwnerId::new(7);
const EPOCH: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

fn header(op: &str, channel: u64) -> Bytes {
    Bytes::from(
        json!({"version": 4, "epoch": EPOCH, "op": op, "channel": channel,
               "guard": null, "subject": null, "tenant": null, "auth_session": null})
        .to_string(),
    )
}

fn message(page: &MountedPage, kind: &str, target: &str) -> Value {
    json!({"version": 1, "connection": page.connection, "page": page.page, "csrf": page.csrf,
           "revision": 0, "event_id": format!("{kind}-1"), "kind": kind, "target": target,
           "payload": {}, "updates": [], "calls": []})
}

async fn mount(runtime: &LivecellRuntime) -> MountedPage {
    runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount the probe page")
}

pub(crate) async fn ask(
    inbound: &Arc<LivecellInbound>,
    source: OwnerId,
    op: &str,
    channel: u64,
    payload: Value,
) -> Value {
    let reply = inbound
        .clone()
        .on_ask_parts(MeshInbound::new(
            Some(source),
            header(op, channel),
            Bytes::from(payload.to_string()),
        ))
        .await
        .expect("inbound reply");
    serde_json::from_slice(reply.header()).expect("reply header")
}

fn retire(forward: &Arc<LivecellForward>, page: &str, session: &str) {
    let body = json!({"retire": {"page": page, "session": session}});
    forward
        .clone()
        .on_socket_tell(MeshInbound::new(
            Some(PEER),
            header("Relay", 0),
            Bytes::from(body.to_string()),
        ))
        .expect("retire tell accepted");
}

fn alive(runtime: &LivecellRuntime, page: &MountedPage) -> bool {
    runtime.touch_connection(&page.session, &page.page).is_ok()
}

/// page token 可以出现在 DOM、日志与分享链接里：只拿到 token 的一方用自己的
/// session 发起作废，不能摘掉 token 主人的页面。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retire_only_drops_a_page_registered_in_the_named_session() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .boot()
        .await
        .expect("boot livecell");
    let forward = running.require_state::<LivecellForward>().unwrap();
    let victim = mount(&runtime).await;
    let attacker = mount(&runtime).await;
    let forked = mount(&runtime).await;

    retire(&forward, &victim.page, &attacker.session);
    retire(&forward, &forked.page, &forked.session);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while alive(&runtime, &forked) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "retire never dropped the forked page"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(
        alive(&runtime, &victim),
        "a forged retire dropped the victim page"
    );
    assert!(alive(&runtime, &attacker));
    running.shutdown().await.expect("shutdown livecell");
}

/// 滚动发布时 remount 落在 drain 中的节点：本机路径必须给可重试的 503，owner 侧
/// 必须回 Draining 让接入节点回落，422 会被浏览器记成一次结构性失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remount_on_a_draining_node_is_retryable() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let inbound = running.require_state::<LivecellInbound>().unwrap();
    let page = mount(&runtime).await;
    runtime.begin_drain();

    let remount = message(&page, "remount", "/probe");
    let request = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(remount.to_string()))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    let forwarded = json!({"session": null, "body": remount});
    let reply = ask(&inbound, PEER, "Message", 0, forwarded).await;
    assert_eq!(reply, json!("Draining"));
    running.shutdown().await.expect("shutdown livecell");
}

type Probed = Arc<Mutex<Vec<Value>>>;
type ProbeSlot = Arc<Mutex<Option<(Arc<LivecellInbound>, Value)>>>;

/// 排在 Livecell 之后：它的 shutdown 运行时 Livecell 已经 drain 但尚未 shutdown，
/// 正好观察 drain 留下的 attachment 状态。
struct DrainProbe {
    inbound: ProbeSlot,
    probed: Probed,
}

impl Plugin for DrainProbe {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.after::<LivecellPlugin>();
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let taken = self.inbound.lock().unwrap().take();
            if let Some((inbound, connect)) = taken {
                let existing = ask(&inbound, LOCAL, "Message", 5, json!({})).await;
                let fresh = ask(&inbound, LOCAL, "Connect", 6, connect).await;
                self.probed.lock().unwrap().extend([existing, fresh]);
            }
            PluginResult::Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_reaps_remote_attachments_and_refuses_new_ones() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let slot = ProbeSlot::default();
    let probed = Probed::default();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .plugin(DrainProbe {
            inbound: slot.clone(),
            probed: probed.clone(),
        })
        .boot()
        .await
        .expect("boot livecell");
    let inbound = running.require_state::<LivecellInbound>().unwrap();
    let attached = mount(&runtime).await;
    let reply = ask(
        &inbound,
        LOCAL,
        "Connect",
        5,
        message(&attached, "connect", "connect"),
    )
    .await;
    assert_eq!(reply["Inline"]["http_status"], 200, "{reply}");
    let before = ask(&inbound, LOCAL, "Message", 5, json!({})).await;
    assert_eq!(
        before["Inline"]["http_status"], 400,
        "attachment answers before drain: {before}"
    );
    let later = mount(&runtime).await;
    *slot.lock().unwrap() = Some((inbound, message(&later, "connect", "connect")));

    running.shutdown().await.expect("shutdown livecell");

    assert_eq!(
        probed.lock().unwrap().as_slice(),
        [json!("Missing"), json!("Draining")]
    );
}
