use super::handshake;
use crate::livecell::forward::{LcHeader, LcOp, LivecellForward};
use crate::livecell::mesh::scripted::{connect_message, forward_on, ScriptedMesh, Sent};
use crate::livecell::mesh::{MeshInbound, OwnerId};
use bytes::Bytes;
use kxed_livecell::Viewer;
use serde_json::{json, Value};
use std::sync::Arc;

const OWNER: OwnerId = OwnerId::new(1);
const RELAY: OwnerId = OwnerId::new(2);

/// owner 处理一次接入节点发来的 ask，返回回程头的 JSON 形态。
async fn owner_answers(owner: &LivecellForward, header: Bytes, payload: Bytes) -> Value {
    let reply = Arc::new(owner.inbound())
        .on_ask_parts(MeshInbound::new(Some(RELAY), header, payload))
        .await
        .expect("owner reply");
    serde_json::from_slice(reply.header()).expect("reply header")
}

fn detach_tells(mesh: &ScriptedMesh) -> Vec<Sent> {
    mesh.take_tells()
        .into_iter()
        .filter(|(target, header, _)| {
            *target == OWNER
                && LcHeader::decode(header).is_ok_and(|header| header.op == LcOp::Detach)
        })
        .collect()
}

/// facade 在握手 ask 的 await 点丢弃 handler future：owner 已经附着的连接必须被同步 Detach 立即摘除，推送泵不能对着一个已不存在的浏览器连接跑到 ttl。
#[tokio::test]
async fn dropping_the_proxy_during_the_connect_ask_detaches_the_owner_attachment() {
    let owner = Arc::new(forward_on(ScriptedMesh::new(OWNER, vec![OWNER, RELAY])));
    let relay_mesh = ScriptedMesh::new(RELAY, vec![OWNER, RELAY]);
    let relay = Arc::new(forward_on(relay_mesh.clone()));
    let page = owner
        .runtime()
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let raw = connect_message(&page).to_vec();
    let proxy = tokio::spawn({
        let relay = relay.clone();
        async move {
            let viewer = Viewer::anonymous();
            handshake(&relay, OWNER, &viewer, raw).await.is_some()
        }
    });
    relay_mesh.asked.notified().await;
    let (_, connect, payload) = relay_mesh.take_asks().remove(0);
    let channel = LcHeader::decode(&connect).unwrap().channel;
    let reply = owner_answers(&owner, connect, payload).await;
    assert_eq!(reply["Inline"]["http_status"], 200, "{reply}");

    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());
    let mut detached = detach_tells(&relay_mesh);
    assert_eq!(
        detached.len(),
        1,
        "the dropped handshake detaches synchronously"
    );
    let (_, detach, _) = detached.remove(0);
    assert_eq!(LcHeader::decode(&detach).unwrap().channel, channel);
    owner
        .clone()
        .on_socket_tell(MeshInbound::new(Some(RELAY), detach, Bytes::new()))
        .unwrap();

    let message = LcHeader {
        channel,
        ..LcHeader::from_viewer(relay.epoch(), LcOp::Message, &Viewer::anonymous())
    };
    let header = message.encode().unwrap();
    let after = owner_answers(&owner, header, Bytes::from(json!({}).to_string())).await;
    assert_eq!(
        after,
        json!("Missing"),
        "the owner no longer holds the attachment"
    );
}
