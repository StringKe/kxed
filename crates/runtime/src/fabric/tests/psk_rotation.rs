use crate::fabric::auth::{FabricKeyring, HandshakeRole, KeySlot};
use crate::fabric::session::{exchange_hello, PeerHello};
use crate::fabric::wire_shape::WireShapes;
use crate::fabric::{FabricPsk, NodeId, ProcessCapabilities, TaskAdmissionGates};
use kxed_core::SecretString;
use std::io::ErrorKind;
use tokio::net::{TcpListener, TcpStream};

const OLD: &str = "rotation-old-secret-0123456789abcdef";
const NEW: &str = "rotation-new-secret-0123456789abcdef";
const OTHER: &str = "rotation-other-secret-0123456789abc";

fn keyring(primary: &str, accept: Option<&str>) -> FabricKeyring {
    FabricKeyring::for_config(Some(&FabricPsk {
        primary: SecretString::from(primary),
        accept: accept.map(SecretString::from),
    }))
}

fn sample_hello(id: u128) -> PeerHello {
    PeerHello {
        node: NodeId(id),
        generation: 1,
        capabilities: ProcessCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

/// 一次完整握手加 Hello 交换（Hello 走 record 层）；返回 responder 认证用的钥与 initiator 的结果。
async fn connect(
    responder: FabricKeyring,
    initiator: FabricKeyring,
) -> (std::io::Result<KeySlot>, std::io::Result<PeerHello>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let shapes = WireShapes::default();
        exchange_hello(
            stream,
            sample_hello(1),
            &shapes,
            &responder,
            HandshakeRole::Responder,
        )
        .await
        .map(|(secure, remote, _)| {
            assert_eq!(remote.node, NodeId(2));
            secure.key_slot()
        })
    });
    let stream = TcpStream::connect(addr).await.unwrap();
    let shapes = WireShapes::default();
    let client = exchange_hello(
        stream,
        sample_hello(2),
        &shapes,
        &initiator,
        HandshakeRole::Initiator,
    )
    .await
    .map(|(secure, remote, _)| {
        assert_eq!(secure.key_slot(), KeySlot::Primary);
        remote
    });
    (server.await.unwrap(), client)
}

/// 三阶段轮换里每个混布时刻：发送方只用 primary，接收方按 primary、accept 逐把试，任意两两都能互通。
#[tokio::test]
async fn every_mixed_stage_of_a_rotation_interoperates() {
    let cases = [
        (
            keyring(OLD, Some(NEW)),
            keyring(OLD, None),
            KeySlot::Primary,
        ),
        (
            keyring(OLD, Some(NEW)),
            keyring(NEW, Some(OLD)),
            KeySlot::Accept,
        ),
        (
            keyring(NEW, Some(OLD)),
            keyring(OLD, Some(NEW)),
            KeySlot::Accept,
        ),
        (
            keyring(NEW, None),
            keyring(NEW, Some(OLD)),
            KeySlot::Primary,
        ),
    ];
    for (index, (responder, initiator, slot)) in cases.into_iter().enumerate() {
        let (server, client) = connect(responder, initiator).await;
        assert_eq!(server.unwrap(), slot, "case {index}");
        assert_eq!(client.unwrap().node, NodeId(1), "case {index}");
    }
}

/// 不在钥环里的钥两侧都按认证失败报出，accept 钥不会放宽成任意钥。
#[tokio::test]
async fn a_key_outside_the_keyring_is_denied_on_both_sides() {
    let (server, client) = connect(keyring(OLD, Some(NEW)), keyring(OTHER, None)).await;
    assert_eq!(server.unwrap_err().kind(), ErrorKind::PermissionDenied);
    assert_eq!(client.unwrap_err().kind(), ErrorKind::PermissionDenied);
}
