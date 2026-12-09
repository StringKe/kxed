use super::cipher::{HandshakeRole, RecordKeys};
use super::resolver::noise_builder;
use super::SecureStream;
use kxed_core::{ExposeSecret, SecretString};
use snow::HandshakeState;
use std::fmt;
use std::io;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Noise 协议参数：前向保密 X25519 + PSK 双向认证 + AES-256-GCM + SHA-256。
pub const NOISE_PARAMS: &str = "Noise_NNpsk0_25519_AESGCM_SHA256";
/// 明文 preamble 长度：`[4B magic][1B version]`。
pub const PREAMBLE_LEN: usize = 5;
/// NNpsk0 两条握手消息都只有 32B 公钥加 16B tag，payload 为空。
pub const MAX_HANDSHAKE_MESSAGE: usize = 1024;

/// 协议握手配置文件，用于隔离不同集群子协议（如 Fabric 与 Consensus）的魔数、版本与 Noise prologue 上下文。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandshakeProfile {
    pub magic: [u8; 4],
    pub version: u8,
    pub prologue_context: &'static [u8],
}

impl HandshakeProfile {
    pub const fn new(magic: [u8; 4], version: u8, prologue_context: &'static [u8]) -> Self {
        Self {
            magic,
            version,
            prologue_context,
        }
    }

    pub const fn preamble(&self) -> [u8; PREAMBLE_LEN] {
        [
            self.magic[0],
            self.magic[1],
            self.magic[2],
            self.magic[3],
            self.version,
        ]
    }
}

/// 认证成功所使用的密钥槽位（主钥或轮换过渡期的接受钥）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySlot {
    Primary = 0,
    Accept = 1,
}

impl KeySlot {
    pub const ALL: [KeySlot; 2] = [KeySlot::Primary, KeySlot::Accept];

    pub fn label(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Accept => "accept",
        }
    }
}

/// 32 字节 Noise PSK 密钥材料，Drop 时自动清零。
#[derive(Clone)]
pub struct PskKey([u8; 32]);

impl PskKey {
    /// 直接从已派生的 32 字节 Noise PSK 构造。
    pub const fn from_raw(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// 使用 blake3 `derive_key` 从 `SecretString` 派生 32 字节 Noise PSK。
    pub fn from_secret(context: &str, secret: &SecretString) -> Self {
        Self::from_material(context, secret.expose_secret().as_bytes())
    }

    /// 使用 blake3 `derive_key` 从字节材料派生 32 字节 Noise PSK。
    pub fn from_material(context: &str, material: &[u8]) -> Self {
        Self(blake3::derive_key(context, material))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Drop for PskKey {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

/// 支持主/备双密钥轮换的 PSK 密钥环。
/// Initiator 恒使用 `primary`；Responder 按 `primary` -> `accept` 顺序试解。
#[derive(Clone)]
pub struct PskKeyring {
    primary: PskKey,
    accept: Option<PskKey>,
}

impl PskKeyring {
    pub fn single(primary: PskKey) -> Self {
        Self {
            primary,
            accept: None,
        }
    }

    pub fn with_rotation(primary: PskKey, accept: Option<PskKey>) -> Self {
        Self { primary, accept }
    }

    pub fn primary(&self) -> &PskKey {
        &self.primary
    }

    pub fn candidates(&self) -> impl Iterator<Item = (KeySlot, &PskKey)> {
        std::iter::once((KeySlot::Primary, &self.primary))
            .chain(self.accept.iter().map(|key| (KeySlot::Accept, key)))
    }
}

/// 对端 preamble 协议版本与本端不匹配。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionMismatchError {
    pub remote: u8,
    pub expected: u8,
}

impl fmt::Display for VersionMismatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cluster transport peer speaks version {}, this node speaks {}",
            self.remote, self.expected
        )
    }
}

impl std::error::Error for VersionMismatchError {}

fn permission_denied(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

/// 在 TCP 连接上执行明文 preamble 交换与 Noise NNpsk0 双向认证握手，成功后返回加密 [`SecureStream`]。
pub async fn handshake(
    mut stream: TcpStream,
    profile: &HandshakeProfile,
    keys: &PskKeyring,
    role: HandshakeRole,
) -> io::Result<SecureStream> {
    let _ = stream.set_nodelay(true);
    let local = profile.preamble();
    stream.write_all(&local).await?;
    let mut remote = [0u8; PREAMBLE_LEN];
    stream.read_exact(&mut remote).await?;
    let prologue = build_prologue(profile, remote, role)?;
    let mut message = [0u8; MAX_HANDSHAKE_MESSAGE];
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];
    let (mut state, slot) = match role {
        HandshakeRole::Initiator => {
            let mut state = build_noise_state(&prologue, keys.primary(), role)?;
            let len = state
                .write_message(&[], &mut message)
                .map_err(io::Error::other)?;
            send_message(&mut stream, &message[..len]).await?;
            let received = recv_message(&mut stream, &mut message)
                .await
                .map_err(|_| permission_denied("cluster PSK handshake was cut short"))?;
            state
                .read_message(&message[..received], &mut payload)
                .map_err(|_| permission_denied("cluster PSK verification failed"))?;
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
        return Err(io::Error::other("cluster handshake did not finish"));
    }
    let record_keys = RecordKeys::from_split(state.dangerously_get_raw_split(), role);
    Ok(SecureStream::new(stream, record_keys, slot))
}

fn respond(
    prologue: &[u8],
    keys: &PskKeyring,
    msg1: &[u8],
) -> io::Result<(HandshakeState, KeySlot)> {
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];
    for (slot, key) in keys.candidates() {
        let mut state = build_noise_state(prologue, key, HandshakeRole::Responder)?;
        if state.read_message(msg1, &mut payload).is_ok() {
            return Ok((state, slot));
        }
    }
    Err(permission_denied("cluster PSK verification failed"))
}

#[cfg(feature = "fuzz")]
pub fn respond_to(
    profile: &HandshakeProfile,
    remote: [u8; PREAMBLE_LEN],
    keys: &PskKeyring,
    msg1: &[u8],
) -> io::Result<HandshakeState> {
    let prologue = build_prologue(profile, remote, HandshakeRole::Responder)?;
    respond(&prologue, keys, msg1).map(|(state, _)| state)
}

#[cfg(feature = "fuzz")]
pub fn negotiate(
    profile: &HandshakeProfile,
    remote: [u8; PREAMBLE_LEN],
    key: &PskKey,
    role: HandshakeRole,
) -> io::Result<HandshakeState> {
    build_noise_state(&build_prologue(profile, remote, role)?, key, role)
}

fn build_prologue(
    profile: &HandshakeProfile,
    remote: [u8; PREAMBLE_LEN],
    role: HandshakeRole,
) -> io::Result<Vec<u8>> {
    if remote[..4] != profile.magic {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid cluster transport magic",
        ));
    }
    if remote[4] != profile.version {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            VersionMismatchError {
                remote: remote[4],
                expected: profile.version,
            },
        ));
    }
    let local = profile.preamble();
    let (first, second) = match role {
        HandshakeRole::Initiator => (local, remote),
        HandshakeRole::Responder => (remote, local),
    };
    let mut prologue = profile.prologue_context.to_vec();
    prologue.extend_from_slice(&first);
    prologue.extend_from_slice(&second);
    Ok(prologue)
}

fn build_noise_state(
    prologue: &[u8],
    key: &PskKey,
    role: HandshakeRole,
) -> io::Result<HandshakeState> {
    let params = NOISE_PARAMS.parse().map_err(io::Error::other)?;
    let builder = noise_builder(params)
        .prologue(prologue)
        .and_then(|builder| builder.psk(0, key.as_bytes()))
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
            "cluster handshake message length",
        ));
    }
    stream.read_exact(&mut buffer[..len]).await?;
    Ok(len)
}
