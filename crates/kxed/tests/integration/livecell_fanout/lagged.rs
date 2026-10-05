//! 本机 WS 循环在 session 推送通道落后时向浏览器投递 livecell:realtime-lagged。

#![cfg(feature = "livecell")]

use super::support::{config_with, connect_ws, mount_page, next_push, start_app};
use super::FanoutPage;
use kxed::plugins::livecell::{Html, LivecellLimits, LivecellPlugin};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lagging_session_channel_reaches_the_local_socket_as_realtime_lagged() {
    let plugin = LivecellPlugin::with_config(LivecellLimits {
        notification_channel_capacity: 1,
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/fanout", || FanoutPage)
    .unwrap();
    let runtime = plugin.runtime();
    let running = start_app(config_with(&[]), plugin).await;
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    const BURST: usize = 64;
    for index in 0..BURST {
        runtime
            .realtime(
                "public:fanout",
                "#clock",
                Html::dangerously_from_raw(format!("<span>BURST-{index}</span>")),
            )
            .await
            .unwrap();
    }
    let mut lagged = false;
    for _ in 0..=BURST {
        let pushed = next_push(&mut socket).await;
        if pushed["effects"][0]["name"] == "livecell:realtime-lagged" {
            lagged = true;
            break;
        }
    }
    assert!(
        lagged,
        "a burst over the channel capacity never surfaced as realtime-lagged"
    );
    running.shutdown().await.unwrap();
}
