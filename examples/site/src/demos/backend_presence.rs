//! Presence 与 WebSocket：每个打开的页面一条 `/live/ws` 连接，登记进「全站」与「本页」两个 presence topic，成员表与变化由框架推给浏览器。

use super::Demo;
use crate::live::{attach, Live};
use kxed::net::{Uid, Ws};
use kxed::plugins::livecell::elements::{HtmlB, HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::tokio::time::timeout;
use std::time::Duration;

const FILE: &str = include_str!("backend_presence.rs");

pub const DEMOS: &[Demo] = &[Demo::view("presence/viewers", FILE, viewers_view)];

// demo: presence/viewers
#[derive(Deserialize)]
struct Hello {
    page: String,
}

/// 浏览器连上后发的第一帧带页面路径；之后服务端只推送 Presence 的 `presence_state` 与 `presence_diff`。
pub async fn viewers(mut socket: Ws) -> Result<(), AppErr> {
    let live = socket.require_state::<Live>()?;
    let Some(_slot) = live.connections.admit(socket.client_ip()) else {
        // 升级已经完成，只在关闭前说明原因：不写这一帧，浏览器只能看到一次普通的断开。
        let _ = socket.send_text(json!({ "rejected": "busy" }).to_string());
        let _ = socket.close();
        return Ok(());
    };
    // 匿名连接没有身份，自己 bind 一个；连接结束时自动解除，成员随之离开。
    socket.bind(Uid::of("viewer", &live.viewer().to_string()))?;
    socket.join_with("presence.site", &json!({}))?;
    send_members(&socket, "presence.site")?;
    let hello = timeout(Duration::from_secs(5), socket.recv()).await;
    if let Ok(Ok(Some(frame))) = hello {
        if let Some(topic) = frame
            .json::<Hello>()
            .ok()
            .and_then(|hello| page_topic(&live, &hello.page))
        {
            socket.join_with(&topic, &json!({}))?;
            send_members(&socket, &topic)?;
        }
    }
    // 之后的帧只是心跳，读到对端离开为止。
    while let Ok(Some(_)) = socket.recv().await {}
    Ok(())
}

/// 自定义 `Ws` 只收到后续的 `presence_diff`，起点的成员表要自己读本进程的全集群副本发给它。
fn send_members(socket: &Ws, topic: &str) -> Result<(), AppErr> {
    let present = socket.topic_presence(topic, 1024)?;
    let members: Vec<_> = present
        .members
        .iter()
        .map(|member| json!({ "id": String::from_utf8_lossy(&member.uid.0) }))
        .collect();
    let frame = json!({ "type": "presence_state", "topic": topic, "members": members });
    socket.send_text(frame.to_string())?;
    Ok(())
}
// end

/// 只有已发布的页面有自己的 topic，浏览器不能借此创建任意个 topic。
fn page_topic(live: &Live, path: &str) -> Option<String> {
    let route = path.trim_end_matches('/');
    let known = route.is_empty() || route == "/docs" || live.library.doc(route).is_some();
    let key = route.trim_start_matches('/').replace('/', "-");
    known.then(|| {
        format!(
            "presence.page.{}",
            if key.is_empty() { "home" } else { &key }
        )
    })
}

fn viewers_view(_ctx: RenderCtx<'_>) -> Html {
    let count = |name: &str| {
        HtmlB::new()
            .data(name, "")
            .child(Html::text("--"))
            .to_html()
    };
    Html::fragment([
        HtmlP::new()
            .class("site-viewers")
            .data("state", "connecting")
            .child(
                HtmlSpan::new()
                    .class("site-viewers-dot")
                    .aria("hidden", "true")
                    .to_html(),
            )
            .child(Html::text("本页 "))
            .child(count("site-viewers-page"))
            .child(Html::text(" 人在看 · 全站 "))
            .child(count("site-viewers-site"))
            .child(Html::text(" 人在线"))
            .to_html(),
        attach(),
    ])
}

#[cfg(test)]
mod tests {
    use crate::demos::harness::booted;
    use crate::live::MAX_OPEN_PER_IP;
    use kxed::testing::TestWsError;

    /// 浏览器靠这一帧分辨「名额已满」与普通断开，前者按退避重试、连续失败后停下。
    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn a_connection_over_the_per_address_cap_is_told_why_before_it_is_closed() {
        let site = booted().await;
        let mut held = Vec::new();
        for _ in 0..MAX_OPEN_PER_IP {
            let mut socket = site.app.ws("/live/ws").await.expect("upgraded");
            socket
                .assert_receive_json(kxed::serde_json::json!({"type": "presence_state"}))
                .await;
            held.push(socket);
        }
        let mut over = site.app.ws("/live/ws").await.expect("upgraded");
        over.assert_receive_json(kxed::serde_json::json!({"rejected": "busy"}))
            .await;
        assert!(matches!(over.recv_text().await, Err(TestWsError::Closed)));
        drop(held);
        site.app.shutdown().await.expect("stops");
    }
}

#[cfg(test)]
mod topic_tests {
    use super::*;
    use crate::checked_in_site;

    #[test]
    fn only_published_pages_get_a_topic_and_the_key_has_no_slashes() {
        let live = checked_in_site().backend.live;
        assert_eq!(
            page_topic(&live, "/").as_deref(),
            Some("presence.page.home")
        );
        assert_eq!(
            page_topic(&live, "/docs/guide/start/").as_deref(),
            Some("presence.page.docs-guide-start")
        );
        assert_eq!(page_topic(&live, "/docs/nowhere"), None);
        assert_eq!(page_topic(&live, "/anything/else"), None);
    }
}
