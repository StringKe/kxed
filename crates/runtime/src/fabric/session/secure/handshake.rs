use super::resolver::noise_builder;
use super::{RecordKeys, SecureStream};
use crate::fabric::auth::{FabricKey, FabricKeyring, HandshakeRole, KeySlot};
use crate::fabric::session::hello::check_hello_version;
use crate::fabric::session::{HELLO_MAGIC, HELLO_VERSION};
use snow::HandshakeState;
use std::io;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(crate) const NOISE_PARAMS: &str = "Noise_NNpsk0_25519_AESGCM_SHA256";
pub(crate) const PROLOGUE_CONTEXT: &[u8] = b"kxed-fabric-noise";
pub(crate) const PREAMBLE_LEN: usize = 5;
/// NNpsk0 两条握手消息都只有 32B 公钥加 16B tag，payload 为空。
pub(crate) const MAX_HANDSHAKE_MESSAGE: usize = 1024;

pub(crate) fn preamble() -> [u8; PREAMBLE_LEN] {
    let mut preamble = [0u8; PREAMBLE_LEN];
    preamble[..4].copy_from_slice(&HELLO_MAGIC);
    preamble[4] = HELLO_VERSION;
    preamble
}

fn permission_denied(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

/// 先交换明文 preamble，版本不同直接报 `HelloVersionMismatch`；再做 Noise NNpsk0。
/// initiator 只用 primary；responder 按钥环顺序逐把试解 msg1，全部失败才断开，不发出任何密钥相关字节。
pub(crate) async fn handshake(
    mut stream: TcpStream,
    keys: &FabricKeyring,
    role: HandshakeRole,
) -> io::Result<SecureStream> {
    let _ = stream.set_nodelay(true);
    let local = preamble();
    stream.write_all(&local).await?;
    let mut remote = [0u8; PREAMBLE_LEN];
    stream.read_exact(&mut remote).await?;
    let prologue = prologue(remote, role)?;
    let mut message = [0u8; MAX_HANDSHAKE_MESSAGE];
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];
    let (mut state, slot) = match role {
        HandshakeRole::Initiator => {
            let mut state = builder(&prologue, keys.primary(), role)?;
            let len = state
                .write_message(&[], &mut message)
                .map_err(io::Error::other)?;
            send_message(&mut stream, &message[..len]).await?;
            let received = recv_message(&mut stream, &mut message)
                .await
                .map_err(|_| permission_denied("Fabric PSK handshake was cut short"))?;
            state
                .read_message(&message[..received], &mut payload)
                .map_err(|_| permission_denied("Fabric PSK verification failed"))?;
            (state, KeySlot::Primary)
        }
        HandshakeRole::Responder => {
            let received = recv_message(&mut stream, &mut message).await?;
            let (mut state, slot) = respond(&prologue, keys, &message[..received])?;
            let len = state
                .write_message(&[], &mut message)
                .map_err(io::Error::other)?;
            send_message(&mut stream, &message[..len]).await?;
            (state, slot)
        }
    };
    if !state.is_handshake_finished() {
        return Err(io::Error::other("Fabric handshake did not finish"));
    }
    let keys = RecordKeys::from_split(state.dangerously_get_raw_split(), role);
    Ok(SecureStream::new(stream, keys, slot))
}

/// snow 的 `HandshakeState` 读失败后不可复用，每把钥都从同一 prologue 重建。
/// NNpsk0 的 msg1 读取不做 DH，多试一把只多一次 hash 与 AES-GCM。
fn respond(
    prologue: &[u8],
    keys: &FabricKeyring,
    msg1: &[u8],
) -> io::Result<(HandshakeState, KeySlot)> {
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];
    for (slot, key) in keys.candidates() {
        let mut state = builder(prologue, key, HandshakeRole::Responder)?;
        if state.read_message(msg1, &mut payload).is_ok() {
            return Ok((state, slot));
        }
    }
    Err(permission_denied("Fabric PSK verification failed"))
}

/// fuzz 的 responder 入口：校验 preamble 后走生产的逐钥试解。
#[cfg(feature = "fuzz")]
pub(crate) fn respond_to(
    remote: [u8; PREAMBLE_LEN],
    keys: &FabricKeyring,
    msg1: &[u8],
) -> io::Result<HandshakeState> {
    let prologue = prologue(remote, HandshakeRole::Responder)?;
    respond(&prologue, keys, msg1).map(|(state, _)| state)
}

/// fuzz 种子按单把钥建 initiator 状态，与生产握手共用 prologue 与 builder。
#[cfg(feature = "fuzz")]
pub(crate) fn negotiate(
    remote: [u8; PREAMBLE_LEN],
    key: &FabricKey,
    role: HandshakeRole,
) -> io::Result<HandshakeState> {
    builder(&prologue(remote, role)?, key, role)
}

/// 校验对端 preamble，并以两端 preamble（initiator 在前）作 prologue：preamble 被篡改时握手失败。
fn prologue(remote: [u8; PREAMBLE_LEN], role: HandshakeRole) -> io::Result<Vec<u8>> {
    if remote[..4] != HELLO_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid fabric magic",
        ));
    }
    check_hello_version(remote[4])?;
    let local = preamble();
    let (first, second) = match role {
        HandshakeRole::Initiator => (local, remote),
        HandshakeRole::Responder => (remote, local),
    };
    let mut prologue = PROLOGUE_CONTEXT.to_vec();
    prologue.extend_from_slice(&first);
    prologue.extend_from_slice(&second);
    Ok(prologue)
}

fn builder(prologue: &[u8], key: &FabricKey, role: HandshakeRole) -> io::Result<HandshakeState> {
    let params = NOISE_PARAMS.parse().map_err(io::Error::other)?;
    let psk = key.noise_psk();
    let builder = noise_builder(params)
        .prologue(prologue)
        .and_then(|builder| builder.psk(0, &psk))
        .map_err(io::Error::other)?;
    match role {
        HandshakeRole::Initiator => builder.build_initiator(),
        HandshakeRole::Responder => builder.build_responder(),
    }
    .map_err(io::Error::other)
}

async fn send_message(stream: &mut TcpStream, message: &[u8]) -> io::Result<()> {
    let mut framed = Vec::with_capacity(2 + message.len());
    framed.extend_from_slice(&(message.len() as u16).to_le_bytes());
    framed.extend_from_slice(message);
    stream.write_all(&framed).await
}

async fn recv_message(
    stream: &mut TcpStream,
    buffer: &mut [u8; MAX_HANDSHAKE_MESSAGE],
) -> io::Result<usize> {
    let mut prefix = [0u8; 2];
    stream.read_exact(&mut prefix).await?;
    let len = usize::from(u16::from_le_bytes(prefix));
    if len > MAX_HANDSHAKE_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "fabric handshake message length",
        ));
    }
    stream.read_exact(&mut buffer[..len]).await?;
    Ok(len)
}
