use super::SecureStream;
use crate::auth::{FabricKey, HandshakeRole};
use crate::session::hello::check_hello_version;
use crate::session::{HELLO_MAGIC, HELLO_VERSION};
use snow::{Builder, HandshakeState};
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
/// 不持同一 PSK 的一方解不开 msg1，responder 验证失败就断开，不发出任何密钥相关字节。
pub(crate) async fn handshake(
    mut stream: TcpStream,
    key: &FabricKey,
    role: HandshakeRole,
) -> io::Result<SecureStream> {
    let _ = stream.set_nodelay(true);
    let local = preamble();
    stream.write_all(&local).await?;
    let mut remote = [0u8; PREAMBLE_LEN];
    stream.read_exact(&mut remote).await?;
    let mut state = negotiate(remote, key, role)?;
    let mut message = [0u8; MAX_HANDSHAKE_MESSAGE];
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];
    match role {
        HandshakeRole::Initiator => {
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
        }
        HandshakeRole::Responder => {
            let received = recv_message(&mut stream, &mut message).await?;
            state
                .read_message(&message[..received], &mut payload)
                .map_err(|_| permission_denied("Fabric PSK verification failed"))?;
            let len = state
                .write_message(&[], &mut message)
                .map_err(io::Error::other)?;
            send_message(&mut stream, &message[..len]).await?;
        }
    }
    let transport = state
        .into_stateless_transport_mode()
        .map_err(io::Error::other)?;
    Ok(SecureStream::new(stream, transport))
}

/// 校验对端 preamble，并以两端 preamble（initiator 在前）作 prologue 建握手状态：preamble 被篡改时握手失败。
pub(crate) fn negotiate(
    remote: [u8; PREAMBLE_LEN],
    key: &FabricKey,
    role: HandshakeRole,
) -> io::Result<HandshakeState> {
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
    builder(&prologue, key, role)
}

fn builder(prologue: &[u8], key: &FabricKey, role: HandshakeRole) -> io::Result<HandshakeState> {
    let params = NOISE_PARAMS.parse().map_err(io::Error::other)?;
    let psk = key.noise_psk();
    let builder = Builder::new(params)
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
