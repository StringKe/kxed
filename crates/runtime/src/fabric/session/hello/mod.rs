use super::secure::{handshake, SecureStream};
use super::{PeerHello, HELLO_LEN, HELLO_VERSION};
use crate::fabric::auth::{FabricKeyring, HandshakeRole};
use crate::fabric::wire_shape::WireShapes;
use tokio::net::TcpStream;

mod codec;

pub(crate) use codec::{decode_hello, encode_hello};
use codec::{shape_count, SHAPE_COUNT, SHAPE_ENTRY};

/// 完成加密握手后在 record 层交换 Hello，返回加密通道、对端身份与它声明的 wire 形状表。
pub(crate) async fn exchange_hello(
    stream: TcpStream,
    local: PeerHello,
    shapes: &WireShapes,
    keys: &FabricKeyring,
    role: HandshakeRole,
) -> std::io::Result<(SecureStream, PeerHello, WireShapes)> {
    let mut secure = handshake(stream, keys, role).await?;
    secure.send(&encode_hello(local, shapes)).await?;
    let fixed = secure.recv_exact(HELLO_LEN + SHAPE_COUNT).await?;
    let count = shape_count([fixed[HELLO_LEN], fixed[HELLO_LEN + 1]])?;
    let entries = secure.recv_exact(count * SHAPE_ENTRY).await?;
    let mut bytes = Vec::with_capacity(fixed.len() + entries.len());
    bytes.extend_from_slice(&fixed);
    bytes.extend_from_slice(&entries);
    let (remote, remote_shapes) = decode_hello(&bytes)?;
    Ok((secure, remote, remote_shapes))
}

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

pub(crate) fn check_hello_version(remote: u8) -> std::io::Result<()> {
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
pub(crate) async fn confirm_admission(
    stream: &mut SecureStream,
    role: HandshakeRole,
    admitted: bool,
) -> std::io::Result<()> {
    if role == HandshakeRole::Responder {
        read_admission(stream).await?;
    }
    let answer = if admitted { ADMITTED } else { REFUSED };
    stream.send(&[answer]).await?;
    if role == HandshakeRole::Initiator && admitted {
        read_admission(stream).await?;
    }
    Ok(())
}

/// 握手已完成、但一侧的成员视图还没有对端：gossip 收敛后会自愈，与连接或认证失败区分开。
#[derive(Debug)]
struct AdmissionRefused(&'static str);

impl std::fmt::Display for AdmissionRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for AdmissionRefused {}

pub(crate) fn admission_refused_error(message: &'static str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::ConnectionRefused,
        AdmissionRefused(message),
    )
}

pub(crate) fn is_admission_refused(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<AdmissionRefused>())
}

async fn read_admission(stream: &mut SecureStream) -> std::io::Result<()> {
    match stream.recv_exact(1).await?[0] {
        ADMITTED => Ok(()),
        REFUSED => Err(admission_refused_error(
            "Fabric peer did not admit this session",
        )),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid Fabric admission answer",
        )),
    }
}
