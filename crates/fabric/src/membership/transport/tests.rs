use super::seal::{HEADER_LEN, OVERHEAD};
use super::{GossipAuthCounters, GossipKeys, GossipTransport};
use crate::auth::{FabricKeyring, KeySlot};
use crate::FabricPsk;
use chitchat::transport::{Socket, Transport, UdpTransport};
use chitchat::{ChitchatEnvelope, ChitchatMessage, ProtocolVersion};
use futures_util::FutureExt;
use kxed_core::SecretString;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const ALPHA: &str = "gossip-secret-alpha-0123456789abcdef";
const BETA: &str = "gossip-secret-beta-0123456789abcdefg";

fn transport_with(cluster: &str, secret: &str, accept: Option<&str>) -> GossipTransport {
    let psk = FabricPsk {
        primary: SecretString::from(secret),
        accept: accept.map(SecretString::from),
    };
    GossipTransport {
        keys: GossipKeys::new(&FabricKeyring::for_config(Some(&psk)), cluster),
        counters: Arc::new(GossipAuthCounters::default()),
        retention: Duration::from_secs(3600),
    }
}

fn transport_in(cluster: &str, secret: &str) -> GossipTransport {
    transport_with(cluster, secret, None)
}

fn rejects(transport: &GossipTransport) -> u64 {
    transport.counters.rejects.load(Ordering::Relaxed)
}

fn accepted(transport: &GossipTransport, slot: KeySlot) -> u64 {
    transport.counters.accepted[slot as usize].load(Ordering::Relaxed)
}

fn transport(secret: &str) -> GossipTransport {
    transport_in("kxed", secret)
}

fn bad_cluster() -> ChitchatEnvelope {
    ChitchatEnvelope {
        version: ProtocolVersion::V0,
        message: ChitchatMessage::BadCluster,
    }
}

fn loopback() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

/// 经 `socket` 封装后的一条完整 datagram。
async fn sealed_datagram(socket: &mut Box<dyn Socket>) -> Vec<u8> {
    let tap = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    socket
        .send(tap.local_addr().unwrap(), bad_cluster())
        .await
        .unwrap();
    let mut buf = [0u8; 256];
    let (len, _) = tap.recv_from(&mut buf).await.unwrap();
    buf[..len].to_vec()
}

async fn plain_datagram() -> Vec<u8> {
    sealed_datagram(&mut UdpTransport.open(loopback()).await.unwrap()).await
}

async fn assert_dropped(receiver: &mut Box<dyn Socket>, label: &str) {
    let outcome = tokio::time::timeout(Duration::from_millis(300), receiver.recv()).await;
    assert!(outcome.is_err(), "{label} reached chitchat");
}

async fn assert_delivered(receiver: &mut Box<dyn Socket>) {
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receiver.recv())
        .await
        .expect("the sealed datagram arrives")
        .unwrap();
    assert_eq!(outcome.envelope, bad_cluster());
}

/// 改动 header（AAD）或密文任一字节都过不了 AEAD；key_id 一致，所以不计入认证拒绝。
#[tokio::test]
async fn tampered_header_or_ciphertext_never_reaches_chitchat() {
    let receiving = transport(ALPHA);
    let mut receiver = receiving.open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let mut peer = transport(ALPHA).open(loopback()).await.unwrap();
    let raw = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    let original = sealed_datagram(&mut peer).await;
    assert!(original.len() >= OVERHEAD);
    for index in [HEADER_LEN - 1, HEADER_LEN, original.len() - 1] {
        let mut tampered = original.clone();
        tampered[index] ^= 0x01;
        raw.send_to(&tampered, target).await.unwrap();
    }
    raw.send_to(&plain_datagram().await, target).await.unwrap();
    assert_dropped(&mut receiver, "a tampered or unsealed datagram").await;
    assert_eq!(rejects(&receiving), 0);
    raw.send_to(&original, target).await.unwrap();
    assert_delivered(&mut receiver).await;
}

/// 同一 datagram 原样重发一次只送达一次。
#[tokio::test]
async fn a_replayed_datagram_is_delivered_once() {
    let mut receiver = transport(ALPHA).open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let mut peer = transport(ALPHA).open(loopback()).await.unwrap();
    let raw = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    let datagram = sealed_datagram(&mut peer).await;
    raw.send_to(&datagram, target).await.unwrap();
    assert_delivered(&mut receiver).await;
    raw.send_to(&datagram, target).await.unwrap();
    assert_dropped(&mut receiver, "a replayed datagram").await;
}

/// 同一集群、不同 PSK 的 datagram 被丢弃并计数；别的集群的 datagram 静默丢弃。
#[tokio::test]
async fn only_a_key_mismatch_inside_the_cluster_counts_as_an_auth_reject() {
    let receiving = transport(ALPHA);
    let mut receiver = receiving.open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let mut foreign = transport_in("kxed-staging", BETA)
        .open(loopback())
        .await
        .unwrap();
    foreign.send(target, bad_cluster()).await.unwrap();
    assert_dropped(&mut receiver, "another cluster's datagram").await;
    assert_eq!(rejects(&receiving), 0);

    let mut stranger = transport(BETA).open(loopback()).await.unwrap();
    stranger.send(target, bad_cluster()).await.unwrap();
    assert_dropped(&mut receiver, "a datagram sealed with another PSK").await;
    assert_eq!(rejects(&receiving), 1);

    let mut peer = transport(ALPHA).open(loopback()).await.unwrap();
    peer.send(target, bad_cluster()).await.unwrap();
    assert_delivered(&mut receiver).await;
}

fn bad_cluster_v1() -> ChitchatEnvelope {
    ChitchatEnvelope {
        version: ProtocolVersion::V1,
        message: ChitchatMessage::BadCluster,
    }
}

/// chitchat 在 select 里丢弃 recv future。解码中途被丢弃后，codec 里残留的输出必须仍归原发送方，
/// 不能与下一个 datagram 的来源地址配对。
#[tokio::test]
async fn a_recv_dropped_mid_decode_keeps_content_paired_with_its_sender() {
    let mut receiver = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let target = receiver.local_addr().unwrap();
    let mut first = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let mut second = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let first_addr = first.local_addr().unwrap();
    let second_addr = second.local_addr().unwrap();

    first.send(target, bad_cluster()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut received = Vec::new();
    if let Some(early) = receiver.recv().now_or_never() {
        received.push(early.unwrap());
    }
    second.send(target, bad_cluster_v1()).await.unwrap();
    while received.len() < 2 {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receiver.recv())
            .await
            .expect("sealed datagrams arrive")
            .unwrap();
        received.push(outcome);
    }
    assert_eq!(received[0].from_addr, first_addr);
    assert_eq!(received[0].envelope, bad_cluster());
    assert_eq!(received[1].from_addr, second_addr);
    assert_eq!(received[1].envelope, bad_cluster_v1());
}

/// 编码中途被丢弃的 send 不能让下一次 send 把上一条的字节发出去。
#[tokio::test]
async fn a_send_dropped_mid_encode_does_not_leak_into_the_next_send() {
    let mut receiver = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let target = receiver.local_addr().unwrap();
    let mut peer = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let early = peer.send(target, bad_cluster()).now_or_never();
    let early_sent = early.is_some();
    peer.send(target, bad_cluster_v1()).await.unwrap();

    let mut expected = Vec::new();
    if early_sent {
        expected.push(bad_cluster());
    }
    expected.push(bad_cluster_v1());
    for envelope in expected {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receiver.recv())
            .await
            .expect("sealed datagram arrives")
            .unwrap();
        assert_eq!(outcome.envelope, envelope);
    }
    let extra = tokio::time::timeout(Duration::from_millis(300), receiver.recv()).await;
    assert!(extra.is_err(), "a dropped encode leaked a datagram");
}

const GAMMA: &str = "gossip-secret-gamma-0123456789abcdef";

/// 轮换中途：持旧 primary、接受新钥的进程能收新钥封装的 datagram，并按 accept 槽计数；
/// 没配 accept 的进程照旧计入认证拒绝。
#[tokio::test]
async fn an_accept_key_admits_datagrams_sealed_with_the_next_key() {
    let rotating = transport_with("kxed", ALPHA, Some(BETA));
    let mut receiver = rotating.open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let mut rotated = transport(BETA).open(loopback()).await.unwrap();
    rotated.send(target, bad_cluster()).await.unwrap();
    assert_delivered(&mut receiver).await;
    let mut current = transport(ALPHA).open(loopback()).await.unwrap();
    current.send(target, bad_cluster()).await.unwrap();
    assert_delivered(&mut receiver).await;
    assert_eq!(accepted(&rotating, KeySlot::Accept), 1);
    assert_eq!(accepted(&rotating, KeySlot::Primary), 1);
    assert_eq!(rejects(&rotating), 0);

    let mut stranger = transport(GAMMA).open(loopback()).await.unwrap();
    stranger.send(target, bad_cluster()).await.unwrap();
    assert_dropped(&mut receiver, "a datagram sealed with a third key").await;
    assert_eq!(rejects(&rotating), 1);
}

/// 本集群另一 `HELLO_VERSION` 的 datagram 在 AEAD 之前丢弃并单独计数；别的集群换了版本仍静默丢弃。
#[tokio::test]
async fn another_hello_version_inside_the_cluster_is_counted() {
    let receiving = transport(ALPHA);
    let mut receiver = receiving.open(loopback()).await.unwrap();
    let target = receiver.local_addr().unwrap();
    let raw = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    let mut peer = transport(ALPHA).open(loopback()).await.unwrap();
    let mut foreign = transport_in("kxed-staging", ALPHA)
        .open(loopback())
        .await
        .unwrap();
    for socket in [&mut peer, &mut foreign] {
        let mut datagram = sealed_datagram(socket).await;
        datagram[3] = crate::HELLO_VERSION.wrapping_sub(1);
        raw.send_to(&datagram, target).await.unwrap();
    }
    assert_dropped(&mut receiver, "a datagram of another Hello version").await;
    let mismatches = receiving
        .counters
        .version_mismatches
        .load(Ordering::Relaxed);
    assert_eq!((mismatches, rejects(&receiving)), (1, 0));
}

/// 重放窗口按 (key_id, salt) 区分发送方：两把钥碰巧用同一 salt 时互不冒充，也不被判伪造。
#[test]
fn the_same_salt_under_two_keys_is_two_senders() {
    use super::replay::ReplayWindow;
    use super::seal::{open, GossipSealer};
    let receiving = transport_with("kxed", ALPHA, Some(BETA));
    let mut window = ReplayWindow::new(Duration::from_secs(60));
    let body = b"delta";
    let mut sealed = |sender: &GossipTransport| {
        let mut buf = vec![0u8; body.len() + OVERHEAD];
        buf[HEADER_LEN..HEADER_LEN + body.len()].copy_from_slice(body);
        let len = GossipSealer::resume(sender.keys.clone(), [9; 16], 0).seal(&mut buf, body.len());
        open(&receiving.keys, &mut window, &mut buf, len)
    };
    assert_eq!(sealed(&transport(ALPHA)).unwrap().1, KeySlot::Primary);
    assert_eq!(sealed(&transport(BETA)).unwrap().1, KeySlot::Accept);
    assert_eq!(
        sealed(&transport(ALPHA)).unwrap_err(),
        super::seal::Dropped::Replayed
    );
    assert_eq!(
        sealed(&transport(GAMMA)).unwrap_err(),
        super::seal::Dropped::KeyMismatch
    );
}
