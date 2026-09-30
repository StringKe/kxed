use super::*;
use crate::auth::{generate_nonce, AuthKey, HandshakeBinding, HandshakeRole, MAC_LEN, NONCE_LEN};

const HELLO_MAGIC_PLAIN: [u8; 4] = HELLO_MAGIC;
const HELLO_MAGIC_AUTH: [u8; 4] = *b"KXEA";

pub async fn exchange_hello(
    stream: &mut TcpStream,
    local: PeerHello,
    auth: Option<&AuthKey>,
    role: HandshakeRole,
) -> std::io::Result<PeerHello> {
    match auth {
        None => exchange_hello_plain(stream, local).await,
        Some(auth_key) => exchange_hello_authenticated(stream, local, auth_key, role).await,
    }
}

async fn exchange_hello_plain(
    stream: &mut TcpStream,
    local: PeerHello,
) -> std::io::Result<PeerHello> {
    let local_bytes = encode_hello(local);
    stream.write_all(&local_bytes).await?;

    let mut remote_bytes = [0u8; HELLO_LEN];
    stream.read_exact(&mut remote_bytes[..HELLO_HEAD]).await?;
    if remote_bytes[..4] == HELLO_MAGIC_AUTH {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "peer requires PSK authentication",
        ));
    }
    if remote_bytes[..4] != HELLO_MAGIC_PLAIN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric magic",
        ));
    }
    check_hello_version(remote_bytes[4])?;
    stream.read_exact(&mut remote_bytes[HELLO_HEAD..]).await?;

    decode_hello(remote_bytes)
}

/// magic 与 version：先读这 5 字节，别的版本改了 Hello 长度时也能报出版本不一致，而不是读超时或 EOF。
const HELLO_HEAD: usize = 5;

/// 对端 Hello 版本与本机不同：wire 不兼容，只能整批替换 binary，单独计数并告警。
#[derive(Debug)]
struct HelloVersionMismatch {
    remote: u8,
}

impl std::fmt::Display for HelloVersionMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Fabric peer speaks Hello version {}, this node speaks {HELLO_VERSION}",
            self.remote
        )
    }
}

impl std::error::Error for HelloVersionMismatch {}

fn check_hello_version(remote: u8) -> std::io::Result<()> {
    if remote == HELLO_VERSION {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        HelloVersionMismatch { remote },
    ))
}

/// 握手错误若是 Hello 版本不一致，返回对端版本。
pub(crate) fn hello_version_mismatch(error: &std::io::Error) -> Option<u8> {
    error
        .get_ref()?
        .downcast_ref::<HelloVersionMismatch>()
        .map(|mismatch| mismatch.remote)
}

const ADMITTED: u8 = 1;
const REFUSED: u8 = 0;

/// hello 只交换身份，双方还要确认对方在自己的成员视图里：发起方先答，响应方收到后才答。
/// 被拒的一方不会装上对端从不读取的 session，发出的 ask 也不会被误结算成 Interrupted。
pub async fn confirm_admission(
    stream: &mut TcpStream,
    role: HandshakeRole,
    admitted: bool,
) -> std::io::Result<()> {
    if role == HandshakeRole::Responder {
        read_admission(stream).await?;
    }
    let answer = if admitted { ADMITTED } else { REFUSED };
    stream.write_all(&[answer]).await?;
    if role == HandshakeRole::Initiator && admitted {
        read_admission(stream).await?;
    }
    Ok(())
}

async fn read_admission(stream: &mut TcpStream) -> std::io::Result<()> {
    let mut answer = [0u8; 1];
    stream.read_exact(&mut answer).await?;
    match answer[0] {
        ADMITTED => Ok(()),
        REFUSED => Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "Fabric peer did not admit this session",
        )),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid Fabric admission answer",
        )),
    }
}

/// PSK transcript：角色前缀 + 连接绑定 + 按角色而不是按本端排序的 hello/nonce。
/// 两侧对同一条连接算出的字节序列一致，跨连接搬运则不一致。
struct AuthTranscript {
    binding: HandshakeBinding,
    initiator_hello: [u8; HELLO_LEN],
    responder_hello: [u8; HELLO_LEN],
    initiator_nonce: [u8; NONCE_LEN],
    responder_nonce: [u8; NONCE_LEN],
}

impl AuthTranscript {
    fn mac_input(&self, role: HandshakeRole) -> Vec<u8> {
        let mut input = Vec::with_capacity(128 + HELLO_LEN * 2 + NONCE_LEN * 2);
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

fn auth_transcript(
    role: HandshakeRole,
    binding: HandshakeBinding,
    local_hello: [u8; HELLO_LEN],
    local_nonce: [u8; NONCE_LEN],
    remote_hello: [u8; HELLO_LEN],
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

async fn exchange_hello_authenticated(
    stream: &mut TcpStream,
    local: PeerHello,
    auth_key: &AuthKey,
    role: HandshakeRole,
) -> std::io::Result<PeerHello> {
    let binding = HandshakeBinding::from_stream(role, stream.local_addr()?, stream.peer_addr()?);
    let local_nonce = generate_nonce();
    let local_hello_bytes = encode_hello_with_magic(local, HELLO_MAGIC_AUTH);

    let mut send_buf = [0u8; HELLO_LEN + NONCE_LEN];
    send_buf[..HELLO_LEN].copy_from_slice(&local_hello_bytes);
    send_buf[HELLO_LEN..].copy_from_slice(&local_nonce);
    stream.write_all(&send_buf).await?;

    let mut remote_hello_bytes = [0u8; HELLO_LEN];
    stream
        .read_exact(&mut remote_hello_bytes[..HELLO_HEAD])
        .await?;
    if remote_hello_bytes[..4] != HELLO_MAGIC_AUTH {
        return Err(permission_denied("peer is not using PSK authentication"));
    }
    check_hello_version(remote_hello_bytes[4])?;

    let mut rest_buf = [0u8; (HELLO_LEN - HELLO_HEAD) + NONCE_LEN];
    stream.read_exact(&mut rest_buf).await?;
    remote_hello_bytes[HELLO_HEAD..].copy_from_slice(&rest_buf[..(HELLO_LEN - HELLO_HEAD)]);
    let remote_hello = decode_hello_with_magic(remote_hello_bytes, HELLO_MAGIC_AUTH)?;

    let mut remote_nonce = [0u8; NONCE_LEN];
    remote_nonce.copy_from_slice(&rest_buf[(HELLO_LEN - HELLO_HEAD)..]);

    let transcript = auth_transcript(
        role,
        binding,
        local_hello_bytes,
        local_nonce,
        remote_hello_bytes,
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

    Ok(remote_hello)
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

pub(super) fn encode_hello(hello: PeerHello) -> [u8; HELLO_LEN] {
    encode_hello_with_magic(hello, HELLO_MAGIC_PLAIN)
}

pub(super) fn decode_hello(bytes: [u8; HELLO_LEN]) -> std::io::Result<PeerHello> {
    decode_hello_with_magic(bytes, HELLO_MAGIC_PLAIN)
}

pub(super) fn encode_hello_with_magic(hello: PeerHello, magic: [u8; 4]) -> [u8; HELLO_LEN] {
    let mut bytes = [0u8; HELLO_LEN];
    bytes[..4].copy_from_slice(&magic);
    bytes[4] = HELLO_VERSION;
    bytes[5..8].copy_from_slice(&hello.capabilities.bits().to_le_bytes()[..3]);
    bytes[8..24].copy_from_slice(&hello.node.to_le_bytes());
    bytes[24..32].copy_from_slice(&hello.generation.to_le_bytes());
    bytes[32] = hello.task_gates.bits();
    bytes
}

pub(super) fn decode_hello_with_magic(
    bytes: [u8; HELLO_LEN],
    expected_magic: [u8; 4],
) -> std::io::Result<PeerHello> {
    if bytes[..4] != expected_magic {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric hello",
        ));
    }
    check_hello_version(bytes[4])?;
    let bits = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], 0]);
    let Some(capabilities) = NodeCapabilities::from_bits(bits) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric capabilities",
        ));
    };
    let Some(task_gates) = TaskAdmissionGates::from_bits(bytes[32]) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid Task admission gates",
        ));
    };
    let mut node = [0u8; 16];
    node.copy_from_slice(&bytes[8..24]);
    let mut generation = [0u8; 8];
    generation.copy_from_slice(&bytes[24..32]);
    Ok(PeerHello {
        node: NodeId(u128::from_le_bytes(node)),
        generation: u64::from_le_bytes(generation),
        capabilities,
        task_gates,
    })
}
