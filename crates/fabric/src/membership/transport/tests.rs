use super::{psk_mismatch, GossipTransport};
use crate::auth::{AuthKey, MAC_LEN};
use chitchat::transport::{Transport, UdpTransport};
use chitchat::{ChitchatEnvelope, ChitchatMessage, ProtocolVersion};
use futures_util::FutureExt;
use kxed_core::SecretString;
use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn only_the_same_cluster_name_with_a_different_psk_suffix_counts() {
    let ours = "kxed:0123456789abcdef";
    assert!(!psk_mismatch("kxed", ours, ours));
    assert!(psk_mismatch("kxed", ours, "kxed"));
    assert!(psk_mismatch("kxed", ours, "kxed:fedcba9876543210"));
    assert!(psk_mismatch("kxed", "kxed", "kxed:fedcba9876543210"));
    assert!(!psk_mismatch("kxed", "kxed", "kxed"));
    assert!(!psk_mismatch("kxed", ours, "other"));
    assert!(!psk_mismatch("kxed", ours, "other:fedcba9876543210"));
    assert!(!psk_mismatch("kxed", ours, "kxed-staging"));
    assert!(!psk_mismatch("kxed", ours, "kxed:not-a-psk-suffix"));
}

fn transport(secret: &str) -> GossipTransport {
    GossipTransport {
        key: Some(AuthKey::from_secret(&SecretString::from(secret))),
        configured: "kxed".into(),
        derived: "kxed:0123456789abcdef".into(),
        rejects: Arc::new(AtomicU64::new(0)),
    }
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

async fn plain_bytes() -> Vec<u8> {
    let tap = tokio::net::UdpSocket::bind(loopback()).await.unwrap();
    let mut plain = UdpTransport.open(loopback()).await.unwrap();
    plain
        .send(tap.local_addr().unwrap(), bad_cluster())
        .await
        .unwrap();
    let mut buf = [0u8; 64];
    let (len, _) = tap.recv_from(&mut buf).await.unwrap();
    buf[..len].to_vec()
}

/// 报文 MAC 缺失、被篡改或出自别的 PSK 的 datagram 都到不了 chitchat；同一 PSK 的报文照常送达。
#[tokio::test]
async fn only_datagrams_sealed_with_the_same_psk_reach_chitchat() {
    let mut receiver = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let target = receiver.local_addr().unwrap();
    let mut peer = transport("gossip-secret-alpha")
        .open(loopback())
        .await
        .unwrap();
    let mut stranger = transport("gossip-secret-beta")
        .open(loopback())
        .await
        .unwrap();
    let raw = tokio::net::UdpSocket::bind(loopback()).await.unwrap();

    let plain = plain_bytes().await;
    raw.send_to(&plain, target).await.unwrap();
    let mut tampered = plain.clone();
    tampered.extend_from_slice(&[0u8; MAC_LEN]);
    raw.send_to(&tampered, target).await.unwrap();
    stranger.send(target, bad_cluster()).await.unwrap();
    let dropped = tokio::time::timeout(Duration::from_millis(300), receiver.recv()).await;
    assert!(
        dropped.is_err(),
        "an unauthenticated datagram reached chitchat"
    );

    let sender = peer.local_addr().unwrap();
    peer.send(target, bad_cluster()).await.unwrap();
    let received = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .expect("the sealed datagram arrives")
        .unwrap();
    assert_eq!(received.from_addr, sender);
    assert_eq!(received.envelope, bad_cluster());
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
        let outcome = tokio::time::timeout(Duration::from_secs(3), receiver.recv())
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
        let outcome = tokio::time::timeout(Duration::from_secs(3), receiver.recv())
            .await
            .expect("sealed datagram arrives")
            .unwrap();
        assert_eq!(outcome.envelope, envelope);
    }
    let extra = tokio::time::timeout(Duration::from_millis(300), receiver.recv()).await;
    assert!(extra.is_err(), "a dropped encode leaked a datagram");
}
