use super::run;
use crate::livecell::forward::{LcHeader, LcOp, LivecellForward};
use crate::livecell::mesh::scripted::{
    Browser, ScriptedMesh, browser_socket, connect_message, forward_on,
};
use crate::livecell::mesh::{MeshInbound, OwnerId};
use bytes::Bytes;
use kxed_core::http::ws::WsMessage as Message;
use kxed_core::testing::EVENT_LIMIT;
use kxed_livecell::{ClientMessage, Viewer};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

const OWNER: OwnerId = OwnerId::new(1);
const RELAY: OwnerId = OwnerId::new(2);

struct Proxied {
    browser: Arc<Browser>,
    inbound: mpsc::UnboundedSender<Message>,
    owner: Arc<LivecellForward>,
    owner_mesh: Arc<ScriptedMesh>,
    relay: Arc<LivecellForward>,
    relay_mesh: Arc<ScriptedMesh>,
    /// 接入节点握手时发出的 header：带它的 epoch 与这条连接的通道号。
    handshake: LcHeader,
    session: tokio::task::JoinHandle<()>,
}

/// 浏览器经 `RELAY` 代理到 `OWNER` 上的 `/probe`，握手帧已写给浏览器。
async fn proxied_session(recovery: bool) -> Proxied {
    let owner_mesh = ScriptedMesh::new(OWNER, vec![OWNER, RELAY]);
    let owner = Arc::new(forward_on(owner_mesh.clone()));
    let relay_mesh = ScriptedMesh::new(RELAY, vec![OWNER, RELAY]);
    let relay = Arc::new(forward_on(relay_mesh.clone()));
    relay.runtime().set_recovery_enabled(recovery);
    let page = owner
        .runtime()
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let raw = connect_message(&page).to_vec();
    let message: ClientMessage = serde_json::from_slice(&raw).unwrap();
    let (shutdown, stop) = watch::channel(false);
    let (socket, browser, inbound) = browser_socket(stop);
    let session = tokio::spawn({
        let relay: Arc<LivecellForward> = relay.clone();
        async move {
            let _host_keeps_the_connection = shutdown;
            run(
                socket,
                relay.runtime(),
                relay,
                OWNER,
                Viewer::anonymous(),
                message,
                raw,
            )
            .await
            .unwrap();
        }
    });
    relay_mesh.asked.notified().await;
    let (_, connect, payload) = relay_mesh.take_asks().remove(0);
    let handshake = LcHeader::decode(&connect).unwrap();
    let reply = Arc::new(owner.inbound())
        .on_ask_parts(MeshInbound::new(Some(RELAY), connect, payload))
        .await
        .expect("owner reply");
    relay_mesh.answer(Ok(reply));
    assert_eq!(
        browser.frame(0).await["page"],
        json!(page.page),
        "the handshake reaches the browser"
    );
    Proxied {
        browser,
        inbound,
        owner,
        owner_mesh,
        relay,
        relay_mesh,
        handshake,
        session,
    }
}

/// 代理会话完成握手后，owner 在 plugin drain 中回收全部 attachment 并回告接入节点。
async fn drained_session(
    recovery: bool,
) -> (
    Arc<Browser>,
    mpsc::UnboundedSender<Message>,
    Arc<ScriptedMesh>,
    tokio::task::JoinHandle<()>,
) {
    let Proxied {
        browser,
        inbound,
        owner,
        owner_mesh,
        relay,
        relay_mesh,
        session,
        ..
    } = proxied_session(recovery).await;
    owner.attachments().reap_all();
    let detach = owner_mesh
        .take_tells()
        .into_iter()
        .find(|(target, header, _)| {
            *target == RELAY
                && LcHeader::decode(header).is_ok_and(|header| header.op == LcOp::Detach)
        })
        .expect("the owner announces the eviction");
    relay
        .clone()
        .on_socket_tell(MeshInbound::new(Some(OWNER), detach.1, Bytes::new()))
        .unwrap();
    (browser, inbound, relay_mesh, session)
}

fn remount_reason(frame: &Value) -> Option<&str> {
    frame["effects"]
        .as_array()?
        .iter()
        .find(|effect| effect["kind"] == "remount")?["reason"]
        .as_str()
}

/// recovery 开启：owner drain 后连接保持，先推一条 unavailable 重挂信号，下一条命令不再转发，同样回 unavailable 并回显 event_id。
#[tokio::test]
async fn a_drained_owner_leaves_the_proxied_socket_open_and_answers_with_unavailable_remounts() {
    let (browser, inbound, relay_mesh, session) = drained_session(true).await;
    let pushed = browser.frame(1).await;
    assert_eq!(remount_reason(&pushed), Some("unavailable"), "{pushed}");
    assert!(pushed.get("event_id").is_none(), "{pushed}");

    let command = json!({"version": 1, "kind": "event", "event_id": "after-drain", "target": "x", "revision": 1, "page": pushed["page"]});
    inbound
        .send(Message::Text(command.to_string().into()))
        .unwrap();
    let answered = browser.frame(2).await;
    assert_eq!(remount_reason(&answered), Some("unavailable"), "{answered}");
    assert_eq!(answered["event_id"], "after-drain");
    assert!(
        relay_mesh.take_asks().is_empty(),
        "the command is not forwarded to the drained owner"
    );
    tokio::time::timeout(EVENT_LIMIT, session)
        .await
        .expect("the session ends after answering")
        .unwrap();
}

/// 接入节点整条丢掉一条回推后，即使 owner 不再推送，浏览器也立即收到 topic_lagged。
#[tokio::test]
async fn a_push_dropped_at_the_relay_is_followed_by_lagged_without_another_push() {
    let proxied = proxied_session(true).await;
    let header = LcHeader {
        channel: proxied.handshake.channel,
        ..LcHeader::from_viewer(proxied.handshake.epoch, LcOp::Message, &Viewer::anonymous())
    };
    let oversized = json!({
        "$kxed": "chunk", "id": "dropped", "index": 0,
        "total": kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS + 1, "data": "",
    });
    proxied
        .relay
        .clone()
        .on_socket_tell(MeshInbound::new(
            Some(OWNER),
            header.encode().unwrap(),
            Bytes::from(oversized.to_string()),
        ))
        .unwrap();
    let lagged = proxied.browser.frame(1).await;
    assert_eq!(lagged["error"]["code"], "topic_lagged", "{lagged}");
    proxied.session.abort();
}

/// recovery 关闭：按合同断开连接，由浏览器重连，不推重挂信号。
#[tokio::test]
async fn without_recovery_a_drained_owner_closes_the_proxied_socket() {
    let (browser, _inbound, _relay_mesh, session) = drained_session(false).await;
    tokio::time::timeout(EVENT_LIMIT, session)
        .await
        .expect("the session closes")
        .unwrap();
    assert_eq!(browser.len(), 1, "only the handshake was written");
}
