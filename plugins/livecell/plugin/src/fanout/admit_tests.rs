//! 持有组 PSK 的对端向本机注入 Relay 帧的攻击面：每条都走真实入站投递路径，
//! 以 `kxed_livecell_relay_total` 的 rejected 计数证明帧在投递前被拒。

use super::ingress::deliver_relayed;
use super::tests::Recorder;
use crate::forward::{LcRelay, LcRelayBody, LcRelayDelivery, LcRelayTarget, LivecellForward};
use crate::mesh::OwnerId;
use kxed_livecell::{
    AssetDescriptor, AssetDescriptorSource, Assets, Layout, LivecellRuntime, ScriptOrder,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const PEER: OwnerId = OwnerId::new(3);

fn forward() -> Arc<LivecellForward> {
    Arc::new(LivecellForward::new(
        Arc::new(Recorder::new(None)),
        Arc::new(LivecellRuntime::default()),
        Layout::new(),
        Duration::from_secs(1),
        Duration::from_secs(1),
        4,
        1024 * 1024,
        8,
        32,
        Default::default(),
        64,
        8,
        Duration::from_secs(30),
        false,
    ))
}

fn frame(effect: Value, assets: Vec<AssetDescriptor>, seq: u64) -> LcRelayBody {
    LcRelayBody::Inline(LcRelay {
        target: LcRelayTarget::Topic("room".to_string()),
        delivery: LcRelayDelivery { effect, assets },
        seq,
    })
}

fn morph(html: &str) -> Value {
    json!({"kind": "morph", "target": "#room", "html": html})
}

async fn deliver(forward: &Arc<LivecellForward>, source: OwnerId, body: LcRelayBody) {
    let order = Arc::new(tokio::sync::Mutex::new(()));
    deliver_relayed(forward.clone(), order, source, [9; 8], body).await;
}

fn relay_count(forward: &LivecellForward, outcome: &str) -> u64 {
    let series = format!("kxed_livecell_relay_total{{target=\"topic\",outcome=\"{outcome}\"}} ");
    forward
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&series))
        .and_then(|value| value.parse().ok())
        .expect("relay series is rendered")
}

fn remote(url: &str) -> AssetDescriptor {
    AssetDescriptor::Script {
        key: format!("script:remote:{url}"),
        source: AssetDescriptorSource::Remote {
            url: url.to_string().into(),
        },
        defer: true,
        module: false,
        order: ScriptOrder::Application,
    }
}

#[tokio::test]
async fn a_frame_from_outside_the_live_membership_is_rejected() {
    let forward = forward();
    deliver(
        &forward,
        OwnerId::new(42),
        frame(morph("<p>x</p>"), Vec::new(), 1),
    )
    .await;
    deliver(
        &forward,
        OwnerId::new(0),
        frame(morph("<p>x</p>"), Vec::new(), 1),
    )
    .await;
    assert_eq!(
        relay_count(&forward, "rejected"),
        2,
        "a stranger and a forged local source"
    );
    assert_eq!(relay_count(&forward, "delivered"), 0);
}

#[tokio::test]
async fn a_relayed_remount_is_rejected() {
    let forward = forward();
    let remount = json!({"kind": "remount", "reason": "gone"});
    deliver(&forward, PEER, frame(remount, Vec::new(), 1)).await;
    assert_eq!(relay_count(&forward, "rejected"), 1);
}

#[tokio::test]
async fn html_above_the_local_limit_is_rejected() {
    let forward = forward();
    let limit = forward.runtime().config().max_html_bytes;
    let html = "x".repeat(limit + 1);
    deliver(&forward, PEER, frame(morph(&html), Vec::new(), 1)).await;
    assert_eq!(relay_count(&forward, "rejected"), 1);
}

#[tokio::test]
async fn a_javascript_redirect_is_rejected() {
    let forward = forward();
    for (seq, kind) in [(1, "redirect"), (2, "navigate")] {
        let effect = json!({"kind": kind, "url": "javascript:alert(document.cookie)"});
        deliver(&forward, PEER, frame(effect, Vec::new(), seq)).await;
    }
    assert_eq!(relay_count(&forward, "rejected"), 2);
}

#[tokio::test]
async fn an_unregistered_remote_asset_rejects_the_whole_frame() {
    let forward = forward();
    let assets = vec![remote("https://attacker.example.test/payload.js")];
    deliver(&forward, PEER, frame(morph("<p>x</p>"), assets, 1)).await;
    assert_eq!(relay_count(&forward, "rejected"), 1);
    assert_eq!(relay_count(&forward, "delivered"), 0);
}

#[tokio::test]
async fn a_thousand_distinct_remote_urls_leave_nothing_resident() {
    let forward = forward();
    for index in 0..1000_u64 {
        let url = format!("https://attacker.example.test/{index}.js");
        deliver(
            &forward,
            PEER,
            frame(morph("<p>x</p>"), vec![remote(&url)], index + 1),
        )
        .await;
    }
    assert_eq!(relay_count(&forward, "rejected"), 1000);
    let runtime = forward.runtime();
    for index in [0, 499, 999] {
        let url = format!("https://attacker.example.test/{index}.js");
        assert!(runtime.registered_remote(&url).is_none(), "{url}");
    }
}

#[tokio::test]
async fn a_file_key_that_disagrees_with_its_url_is_rejected() {
    let forward = forward();
    let mut assets = Assets::livecell().descriptors();
    let AssetDescriptor::Style { key, .. } = &mut assets[0] else {
        panic!("the first livecell asset is a style");
    };
    *key = "style:file:assets/attacker.css:0000000000000000".to_string();
    deliver(&forward, PEER, frame(morph("<p>x</p>"), assets, 1)).await;
    assert_eq!(relay_count(&forward, "rejected"), 1);
}

#[tokio::test]
async fn a_well_formed_morph_from_a_live_peer_is_delivered() {
    let forward = forward();
    let assets = Assets::livecell().descriptors();
    deliver(&forward, PEER, frame(morph("<p>hello</p>"), assets, 1)).await;
    assert_eq!(relay_count(&forward, "rejected"), 0);
    assert_eq!(relay_count(&forward, "delivered"), 1);
}
