//! owner 已执行写命令或重挂、回复却放不进暂存表时的合同：命令不能被报成执行前被拒，
//! 重挂建出的 page 不能留在 owner 上占着 max_pages。

use crate::recovery::{ask, PEER};
use crate::scripted::ScriptedMesh;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LivecellLimits, MountedPage};
use kxed_plugin_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellForward,
    LivecellInbound, LivecellPlugin, RenderContext, Viewer,
};
use serde_json::{json, Value};

const BUDGET: usize = 1024 * 1024;

struct Padded {
    bytes: usize,
    clicks: u64,
}

impl LiveComponent for Padded {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.clicks += 1;
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&format!("{}{}", self.clicks, "x".repeat(self.bytes)))
    }
}

fn plugin() -> LivecellPlugin {
    let limits = LivecellLimits {
        max_response_bytes: BUDGET,
        max_html_bytes: BUDGET,
        ..LivecellLimits::default()
    };
    LivecellPlugin::with_config(limits)
        .expect("limits")
        .page("/filler", || Padded {
            bytes: 70 * 1024,
            clicks: 0,
        })
        .expect("register the filler page")
        .page("/big", || Padded {
            bytes: 100 * 1024,
            clicks: 0,
        })
        .expect("register the big page")
}

fn message(page: &MountedPage, kind: &str, target: &str) -> Value {
    json!({"version": 1, "connection": page.connection, "page": page.page, "csrf": page.csrf,
           "revision": 0, "event_id": format!("{kind}-1"), "kind": kind, "target": target,
           "payload": {}, "updates": [], "calls": []})
}

/// 接入节点迟迟不来拉取的首屏把回复暂存表占满，剩余空间小于一条 `/big` 回复。
async fn fill_the_reply_stage(inbound: &std::sync::Arc<LivecellInbound>) {
    for _ in 0..32 {
        let render = json!({"path": "/filler", "query": null, "session": null});
        if ask(inbound, PEER, "Render", 0, render).await == json!("Busy") {
            return;
        }
    }
    panic!("the reply stage never filled up");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_executed_command_whose_reply_cannot_be_staged_is_not_reported_as_rejected() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.stream_budget_bytes", json!(BUDGET))
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .boot()
        .await
        .expect("boot livecell");
    let inbound = running.require_state::<LivecellInbound>().unwrap();
    let forward = running.require_state::<LivecellForward>().unwrap();
    let page = runtime
        .mount("/big", None, Viewer::anonymous())
        .await
        .expect("mount the big page");
    fill_the_reply_stage(&inbound).await;

    let mut event = message(&page, "event", "go");
    event["calls"] = json!([{"method": "go", "params": []}]);
    let reply = ask(
        &inbound,
        PEER,
        "Message",
        0,
        json!({"session": null, "body": event}),
    )
    .await;
    assert_eq!(
        reply["Inline"]["http_status"], 409,
        "an executed command must ask the browser to resync, not to resend: {reply}"
    );

    let pages = runtime.stats().pages;
    let remount = message(&page, "remount", "/big");
    let forwarded = json!({"session": page.session, "body": remount});
    let reply = ask(&inbound, PEER, "Message", 0, forwarded).await;
    assert_eq!(reply, json!("Busy"));
    assert_eq!(
        runtime.stats().pages,
        pages - 1,
        "the replaced page is retired and the undeliverable new page is dropped"
    );
    let metrics = forward.render_metrics();
    assert!(
        metrics.contains("kxed_livecell_remount_total{outcome=\"capacity\"} 1"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_livecell_remount_total{outcome=\"ok\"} 0"),
        "{metrics}"
    );
    running.shutdown().await.expect("shutdown livecell");
}
