//! `auto` 的 forward 与 recovery 跟随运行期 membership：启动配置没有声明集群的进程被别人当 seed 加入后，从那一刻起铸造的 page 带本机 pinned tag，之前的 page 仍在本机执行。

use crate::scripted::{PINNED_TAG, ScriptedMesh, plugin};
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LivecellRuntime, MountedPage};
use kxed_plugins::livecell::Viewer;
use serde_json::json;
use std::time::Duration;

async fn mount(runtime: &LivecellRuntime) -> MountedPage {
    runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount the probe page")
}

fn event(page: &MountedPage) -> Request<Body> {
    let body = json!({"version": 1, "connection": page.connection, "page": page.page,
        "csrf": page.csrf, "revision": page.revision, "event_id": "go-1", "kind": "event",
        "target": "go", "payload": {}, "updates": [], "calls": [{"method": "go", "params": []}]});
    Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// 激活在后台任务里完成，按铸造结果等它生效。
async fn wait_for_pinned_token(runtime: &LivecellRuntime) -> MountedPage {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let page = mount(runtime).await;
        if page.page.len() == 48 {
            return page;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "forward never activated after the peer joined"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_forward_and_recovery_activate_when_a_peer_joins_at_runtime() {
    let (mesh, installed) = ScriptedMesh::single_process().shared();
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(installed)
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell without a configured cluster");
    let router = running.http().expect("http router");
    let before = mount(&runtime).await;
    assert_eq!(before.page.len(), 32, "{}", before.page);
    assert!(!runtime.is_recovery_enabled());

    mesh.observe_peer();
    let after = wait_for_pinned_token(&runtime).await;
    assert_eq!(&after.page[..16], const_hex::encode(PINNED_TAG));
    assert!(runtime.is_recovery_enabled());

    let response = router.call_oneshot(event(&before)).await;
    let status = response.status();
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    running.shutdown().await.expect("shutdown livecell");
}

/// paused time 下 sleep 只在运行时空闲后推进，窗口结束时订阅 membership 的任务都已处理完这次变化。
#[tokio::test(start_paused = true)]
async fn a_disabled_forward_stays_off_when_a_peer_joins() {
    let (mesh, installed) = ScriptedMesh::single_process().shared();
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(installed)
        .config_override("livecell.forward.enabled", json!(false))
        .config_override("livecell.recovery", json!(false))
        .plugin(livecell)
        .boot()
        .await
        .expect("boot livecell with forward disabled");

    mesh.observe_peer();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(mount(&runtime).await.page.len(), 32);
    assert!(!runtime.is_recovery_enabled());
    running.shutdown().await.expect("shutdown livecell");
}
