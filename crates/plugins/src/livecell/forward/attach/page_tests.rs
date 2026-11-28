//! 代理连接经站内导航进入新页面时，即使新页面 `load_async` 的结果在 owner 切换连接所在页面前就已完成，也要经回推送达接入节点。

use crate::livecell::forward::wire::{LcHeader, LcOp, LcReply};
use crate::livecell::mesh::scripted::{
    connect_message, forward_on, navigate_message, NavigationWindow, ScriptedMesh, LOADED_MARKER,
};
use crate::livecell::mesh::OwnerId;
use bytes::Bytes;
use kxed_core::testing::EVENT_LIMIT;
use kxed_livecell::Viewer;
use std::time::Duration;

const OWNER: OwnerId = OwnerId::new(1);
const RELAY: OwnerId = OwnerId::new(2);

fn header(epoch: [u8; 8], op: LcOp, channel: u64) -> LcHeader {
    LcHeader {
        channel,
        ..LcHeader::from_viewer(epoch, op, &Viewer::anonymous())
    }
}

/// 回推给接入节点、载荷里带着加载后渲染的帧。
async fn loaded_push(mesh: &ScriptedMesh) {
    let pushed = async {
        loop {
            let found = mesh
                .take_tells()
                .into_iter()
                .any(|(target, header, payload)| {
                    target == RELAY
                        && LcHeader::decode(&header).is_ok_and(|header| header.op == LcOp::Message)
                        && String::from_utf8_lossy(&payload).contains(LOADED_MARKER)
                });
            if found {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, pushed)
        .await
        .expect("the load result rendered after the navigation reaches the relay");
}

#[tokio::test]
async fn a_load_finished_while_a_proxied_navigation_is_in_flight_is_pushed_to_the_new_page() {
    let owner_mesh = ScriptedMesh::new(OWNER, vec![OWNER, RELAY]);
    let owner = forward_on(owner_mesh.clone());
    let relay = forward_on(ScriptedMesh::new(RELAY, vec![OWNER, RELAY]));
    let runtime = owner.runtime();
    let window = NavigationWindow::register(&runtime);
    let page = runtime
        .mount("/leaving", None, Viewer::anonymous())
        .await
        .unwrap();
    let attachments = owner.attachments();
    let connect = header(relay.epoch(), LcOp::Connect, 1);
    let (reply, _) = attachments
        .connect(&connect, Some(RELAY), &connect_message(&page))
        .await
        .ok()
        .expect("the owner answers the handshake");
    assert!(matches!(
        reply,
        LcReply::Inline {
            http_status: 200,
            ..
        }
    ));

    let message = header(relay.epoch(), LcOp::Message, 1);
    let payload = Bytes::from(navigate_message(&page).to_string());
    let navigated = attachments.message(&message, Some(RELAY), &payload);
    let (navigated, ()) = tokio::join!(navigated, window.load_before_leaving());
    let (reply, _) = navigated.ok().expect("the owner answers the navigation");
    assert!(matches!(
        reply,
        LcReply::Inline {
            http_status: 200,
            ..
        }
    ));

    loaded_push(&owner_mesh).await;
}
