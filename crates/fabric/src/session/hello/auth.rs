use super::codec::{
    decode_hello_with_magic, encode_hello_with_magic, read_hello_rest, HELLO_HEAD, HELLO_MAGIC_AUTH,
};
use super::{check_hello_version, PeerHello, TcpStream};
use crate::auth::{generate_nonce, AuthKey, HandshakeBinding, HandshakeRole, MAC_LEN, NONCE_LEN};
use crate::wire_shape::WireShapes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// PSK transcript：角色前缀 + 连接绑定 + 按角色而不是按本端排序的 hello/nonce。
/// 两侧对同一条连接算出的字节序列一致，跨连接搬运则不一致。
pub(crate) struct AuthTranscript {
    binding: HandshakeBinding,
    initiator_hello: Vec<u8>,
    responder_hello: Vec<u8>,
    initiator_nonce: [u8; NONCE_LEN],
    responder_nonce: [u8; NONCE_LEN],
}

impl AuthTranscript {
    pub(crate) fn mac_input(&self, role: HandshakeRole) -> Vec<u8> {
        let hellos = self.initiator_hello.len() + self.responder_hello.len();
        let mut input = Vec::with_capacity(128 + hellos + NONCE_LEN * 2);
        input.extend_from_slice(role.domain());
        input.push(0);
        self.binding.write_into(&mut input);
        input.extend_from_slice(&self.initiator_hello);
        input.extend_from_slice(&self.responder_hello);
        input.extend_from_slice(&self.initiator_nonce);
        input.extend_from_slice(&self.responder_nonce);
        input
    }
}

pub(crate) fn auth_transcript(
    role: HandshakeRole,
    binding: HandshakeBinding,
    local_hello: Vec<u8>,
    local_nonce: [u8; NONCE_LEN],
    remote_hello: Vec<u8>,
    remote_nonce: [u8; NONCE_LEN],
) -> AuthTranscript {
    match role {
        HandshakeRole::Initiator => AuthTranscript {
            binding,
            initiator_hello: local_hello,
            responder_hello: remote_hello,
            initiator_nonce: local_nonce,
            responder_nonce: remote_nonce,
        },
        HandshakeRole::Responder => AuthTranscript {
            binding,
            initiator_hello: remote_hello,
            responder_hello: local_hello,
            initiator_nonce: remote_nonce,
            responder_nonce: local_nonce,
        },
    }
}

fn permission_denied(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, message)
}

pub(super) async fn exchange_hello_authenticated(
    stream: &mut TcpStream,
    local: PeerHello,
    shapes: &WireShapes,
    auth_key: &AuthKey,
    role: HandshakeRole,
) -> std::io::Result<(PeerHello, WireShapes)> {
    let binding = HandshakeBinding::from_stream(role, stream.local_addr()?, stream.peer_addr()?);
    let local_nonce = generate_nonce();
    let local_hello = encode_hello_with_magic(local, HELLO_MAGIC_AUTH, shapes);
    let mut send_buf = Vec::with_capacity(local_hello.len() + NONCE_LEN);
    send_buf.extend_from_slice(&local_hello);
    send_buf.extend_from_slice(&local_nonce);
    stream.write_all(&send_buf).await?;

    let mut head = [0u8; HELLO_HEAD];
    stream.read_exact(&mut head).await?;
    if head[..4] != HELLO_MAGIC_AUTH {
        return Err(permission_denied("peer is not using PSK authentication"));
    }
    check_hello_version(head[4])?;
    let remote_hello = read_hello_rest(stream, head).await?;
    let mut remote_nonce = [0u8; NONCE_LEN];
    stream.read_exact(&mut remote_nonce).await?;
    let remote = decode_hello_with_magic(&remote_hello, HELLO_MAGIC_AUTH)?;

    let transcript = auth_transcript(
        role,
        binding,
        local_hello,
        local_nonce,
        remote_hello,
        remote_nonce,
    );
    let local_mac = auth_key.compute_mac(&transcript.mac_input(role));
    let expected_input = transcript.mac_input(role.peer());

    // responder 先验后发：不持 PSK 的探测方拿不到任何可搬运的 MAC。
    if role == HandshakeRole::Responder {
        verify_peer_mac(stream, auth_key, &expected_input).await?;
        stream.write_all(&local_mac).await?;
    } else {
        stream.write_all(&local_mac).await?;
        verify_peer_mac(stream, auth_key, &expected_input).await?;
    }

    Ok(remote)
}

/// 对端在 MAC 交换阶段直接断开与 MAC 不符是同一件事：握手没有认证成立。
/// 统一成 PermissionDenied，两侧才都能计入 kxed_fabric_auth_reject_total。
async fn verify_peer_mac(
    stream: &mut TcpStream,
    auth_key: &AuthKey,
    expected_input: &[u8],
) -> std::io::Result<()> {
    let mut remote_mac = [0u8; MAC_LEN];
    if stream.read_exact(&mut remote_mac).await.is_err() {
        return Err(permission_denied("Fabric PSK handshake was cut short"));
    }
    if auth_key.verify_mac(expected_input, &remote_mac) {
        Ok(())
    } else {
        Err(permission_denied(
            "Fabric PSK verification failed: PSK mismatch, or NAT between nodes changed the TCP addresses bound into the MAC",
        ))
    }
}
