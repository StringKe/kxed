use crate::livecell::forward::wire::{LcHeader, LcOp, LcReply};
use crate::livecell::forward::LivecellForward;
use crate::livecell::mesh::scripted::{connect_message, forward_on, ScriptedMesh};
use crate::livecell::mesh::{MeshInbound, OwnerId};
use bytes::Bytes;
use kxed_livecell::Viewer;
use std::sync::Arc;
use std::time::{Duration, Instant};

const OWNER: OwnerId = OwnerId::new(1);
const RELAY: OwnerId = OwnerId::new(2);
const TTL: Duration = Duration::from_secs(30);
const HOLD: Duration = Duration::from_secs(10);

struct Pair {
    owner_mesh: Arc<ScriptedMesh>,
    owner: LivecellForward,
    relay: Arc<LivecellForward>,
}

fn pair() -> Pair {
    let owner_mesh = ScriptedMesh::new(OWNER, vec![OWNER, RELAY]);
    Pair {
        owner: forward_on(owner_mesh.clone()),
        owner_mesh,
        relay: Arc::new(forward_on(ScriptedMesh::new(RELAY, vec![OWNER, RELAY]))),
    }
}

fn header(epoch: [u8; 8], op: LcOp, channel: u64) -> LcHeader {
    LcHeader {
        channel,
        ..LcHeader::from_viewer(epoch, op, &Viewer::anonymous())
    }
}

/// 接入节点的通道号上发起一次代理握手，owner 侧据此附着。
async fn attach(pair: &Pair, channel: u64) {
    let runtime = pair.owner.runtime();
    let page = runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let connect = header(pair.relay.epoch(), LcOp::Connect, channel);
    let reply = pair
        .owner
        .attachments()
        .connect(&connect, Some(RELAY), &connect_message(&page))
        .await
        .ok()
        .expect("the owner answers the handshake");
    assert!(matches!(
        reply.0,
        LcReply::Inline {
            http_status: 200,
            ..
        }
    ));
}

/// owner 回告给接入节点的 Detach：目标是来源节点，epoch 是来源节点自己的。
fn vacated_channels(pair: &Pair) -> Vec<u64> {
    pair.owner_mesh
        .take_tells()
        .into_iter()
        .filter(|(target, _, _)| *target == RELAY)
        .filter_map(|(_, header, _)| LcHeader::decode(&header).ok())
        .filter(|header| header.op == LcOp::Detach && header.epoch == pair.relay.epoch())
        .map(|header| header.channel)
        .collect()
}

/// gossip 视图的短暂抖动不能摘掉仍在服务的代理连接：缺席要持续满一个保持期才回收。
#[tokio::test]
async fn an_absent_source_flap_within_the_leave_hold_keeps_the_attachment() {
    let pair = pair();
    attach(&pair, 1).await;
    let attachments = pair.owner.attachments();
    let start = Instant::now();

    pair.owner_mesh.set_live(vec![OWNER]);
    attachments.reap_at(start);
    attachments.reap_at(start + HOLD / 2);
    pair.owner_mesh.set_live(vec![OWNER, RELAY]);
    attachments.reap_at(start + HOLD / 2 + Duration::from_secs(1));
    pair.owner_mesh.set_live(vec![OWNER]);
    let absent_again = start + HOLD;
    attachments.reap_at(absent_again);
    attachments.reap_at(absent_again + HOLD - Duration::from_secs(1));
    assert_eq!(attachments.len(), 1, "a flap inside the hold reaps nothing");
    assert!(vacated_channels(&pair).is_empty());

    attachments.reap_at(absent_again + HOLD);
    assert_eq!(
        attachments.len(),
        0,
        "a source absent for the whole hold is reaped"
    );
    assert_eq!(vacated_channels(&pair), [1]);
}

/// gossip 判离但接入节点的 keepalive 仍在到达：它还活着，缺席不构成回收理由。
#[tokio::test]
async fn keepalives_during_an_absence_keep_the_attachment() {
    let pair = pair();
    attach(&pair, 2).await;
    let attachments = pair.owner.attachments();
    pair.owner_mesh.set_live(vec![OWNER]);
    let since = Instant::now();
    attachments.reap_at(since);
    tokio::time::sleep(Duration::from_millis(5)).await;
    attachments.keepalive(RELAY, pair.relay.epoch(), 2);

    attachments.reap_at(since + HOLD * 2);
    assert_eq!(attachments.len(), 1);
    assert!(vacated_channels(&pair).is_empty());
}

/// keepalive 丢满 ttl 被摘除后，接入节点必须在下一次 keepalive 之内得知，会话随之告知浏览器重挂或重连，而不是停在收不到推送的连接上。
#[tokio::test]
async fn a_relay_learns_its_reaped_attachment_within_one_keepalive() {
    let pair = pair();
    let (registration, receiver) = pair.relay.open_channel().expect("relay channel");
    let channel = registration.channel();
    attach(&pair, channel).await;
    let attachments = pair.owner.attachments();

    attachments.reap_at(Instant::now() + TTL + Duration::from_secs(1));
    assert_eq!(attachments.len(), 0);
    assert_eq!(
        vacated_channels(&pair),
        [channel],
        "the eviction is announced"
    );
    attachments.keepalive(RELAY, pair.relay.epoch(), channel);
    let mut answered = pair.owner_mesh.take_tells();
    assert_eq!(
        answered.len(),
        1,
        "a keepalive for an unknown attachment is answered"
    );

    let (_, notice, _) = answered.remove(0);
    pair.relay
        .clone()
        .on_socket_tell(MeshInbound::new(Some(OWNER), notice, Bytes::new()))
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receiver.vacated.notified())
        .await
        .expect("the proxied session is told its attachment is gone");
}

/// 接入节点在握手 ask 期间放弃会话时，Detach 可能先于 Connect 落地：迟到的 Connect 不能再附着出无人关闭的 attachment。
#[tokio::test]
async fn a_detach_that_overtakes_the_connect_refuses_the_late_attach() {
    let pair = pair();
    let attachments = pair.owner.attachments();
    attachments.detach(RELAY, pair.relay.epoch(), 4);
    let page = pair
        .owner
        .runtime()
        .mount("/probe", None, Viewer::anonymous())
        .await
        .unwrap();
    let connect = header(pair.relay.epoch(), LcOp::Connect, 4);
    let reply = attachments
        .connect(&connect, Some(RELAY), &connect_message(&page))
        .await
        .ok()
        .expect("the owner answers the handshake");
    assert!(matches!(reply.0, LcReply::Busy));
    assert_eq!(attachments.len(), 0);
}
