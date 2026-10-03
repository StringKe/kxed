use super::{PeerHello, HELLO_VERSION};
use crate::auth::{AuthKey, HandshakeRole};
use crate::wire_shape::WireShapes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

mod auth;
mod codec;

#[cfg(test)]
pub(crate) use auth::auth_transcript;
pub(crate) use codec::{
    decode_hello_with_magic, encode_hello_with_magic, HELLO_MAGIC_AUTH, HELLO_MAGIC_PLAIN,
};
use codec::{read_hello_rest, HELLO_HEAD};

/// 返回对端身份与它声明的 wire 形状表。PSK 模式下 MAC 覆盖包括形状表在内的完整 Hello。
pub(crate) async fn exchange_hello(
    stream: &mut TcpStream,
    local: PeerHello,
    shapes: &WireShapes,
    auth: Option<&AuthKey>,
    role: HandshakeRole,
) -> std::io::Result<(PeerHello, WireShapes)> {
    match auth {
        None => exchange_hello_plain(stream, local, shapes).await,
        Some(auth_key) => {
            auth::exchange_hello_authenticated(stream, local, shapes, auth_key, role).await
        }
    }
}

async fn exchange_hello_plain(
    stream: &mut TcpStream,
    local: PeerHello,
    shapes: &WireShapes,
) -> std::io::Result<(PeerHello, WireShapes)> {
    stream.write_all(&encode_hello(local, shapes)).await?;
    let mut head = [0u8; HELLO_HEAD];
    stream.read_exact(&mut head).await?;
    if head[..4] == HELLO_MAGIC_AUTH {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "peer requires PSK authentication",
        ));
    }
    if head[..4] != HELLO_MAGIC_PLAIN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric magic",
        ));
    }
    check_hello_version(head[4])?;
    decode_hello(&read_hello_rest(stream, head).await?)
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

pub(super) fn encode_hello(hello: PeerHello, shapes: &WireShapes) -> Vec<u8> {
    encode_hello_with_magic(hello, HELLO_MAGIC_PLAIN, shapes)
}

pub(super) fn decode_hello(bytes: &[u8]) -> std::io::Result<(PeerHello, WireShapes)> {
    decode_hello_with_magic(bytes, HELLO_MAGIC_PLAIN)
}
