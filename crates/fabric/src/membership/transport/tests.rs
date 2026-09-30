use super::{psk_mismatch, GossipTransport};
use crate::auth::{AuthKey, MAC_LEN};
use chitchat::transport::{Transport, UdpTransport};
use chitchat::{ChitchatEnvelope, ChitchatMessage, ProtocolVersion};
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
