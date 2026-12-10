//! Fabric TCP 的加密通道：基于共享 `crate::cluster_transport`（Noise NNpsk0 握手 + AES-256-GCM record 层），
//! 绑定 Fabric 专用的 preamble 魔数、协议版本与 `WireFrame` 读写扩展。

#[cfg(any(test, feature = "fuzz"))]
use crate::cluster_transport::PskKey;
use crate::cluster_transport::{self, HandshakeProfile, VersionMismatchError};
use crate::fabric::auth::{FabricKeyring, HandshakeRole};
use crate::fabric::codec::{WireFrame, MAX_FRAME_REST, WIRE_SEGMENTS};
use crate::fabric::session::hello::check_hello_version;
use crate::fabric::session::write::FrameSet;
use crate::fabric::session::{HELLO_MAGIC, HELLO_VERSION};
use bytes::Bytes;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

#[cfg(feature = "fuzz")]
pub(crate) use crate::cluster_transport::MAX_HANDSHAKE_MESSAGE;
#[cfg(test)]
pub(crate) use crate::cluster_transport::{record_keys, NOISE_PARAMS};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use crate::cluster_transport::{
    seal_records, RecordKey, MAX_RECORD_PLAIN, PREAMBLE_LEN,
};
pub(crate) use crate::cluster_transport::{RecordReader, RecordWriter, SecureStream};

pub(crate) const PROLOGUE_CONTEXT: &[u8] = b"kxed-fabric-noise";

pub(crate) const FABRIC_PROFILE: HandshakeProfile =
    HandshakeProfile::new(HELLO_MAGIC, HELLO_VERSION, PROLOGUE_CONTEXT);

#[cfg(any(test, feature = "fuzz"))]
pub(crate) fn preamble() -> [u8; PREAMBLE_LEN] {
    FABRIC_PROFILE.preamble()
}

/// 在 TCP 上执行 Fabric preamble 校验与 Noise NNpsk0 握手，版本不匹配映射为 `HelloVersionMismatch`。
pub(crate) async fn handshake(
    stream: TcpStream,
    keys: &FabricKeyring,
    role: HandshakeRole,
) -> io::Result<SecureStream> {
    let keyring = keys.to_psk_keyring();
    cluster_transport::handshake(stream, &FABRIC_PROFILE, &keyring, role)
        .await
        .map_err(map_version_mismatch)
}

fn map_version_mismatch(error: io::Error) -> io::Error {
    if let Some(mismatch) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<VersionMismatchError>())
    {
        if let Err(mapped) = check_hello_version(mismatch.remote) {
            return mapped;
        }
    }
    error
}

impl<W: AsyncWrite + Unpin> RecordWriter<W> {
    /// 一批 Fabric `WireFrame` 按 record 上限切开逐条加密，最后一次 `write_all`。
    pub(crate) async fn write_frames<F: FrameSet + ?Sized>(
        &mut self,
        frames: &F,
    ) -> io::Result<()> {
        self.write_segmented(|batch| {
            for index in 0..frames.frame_count() {
                let frame: &WireFrame = frames.frame(index);
                for segment in 0..WIRE_SEGMENTS {
                    batch.append(frame.segment(segment))?;
                }
            }
            Ok(())
        })
        .await
    }
}

impl<R: AsyncRead + Unpin> RecordReader<R> {
    /// 读取一条 Fabric `u32` LE 长度前缀帧。
    pub(crate) async fn read_frame(&mut self) -> io::Result<Bytes> {
        self.read_length_prefixed(MAX_FRAME_REST).await
    }
}

/// fuzz 的 responder 入口：校验 preamble 后走生产的逐钥试解。
#[cfg(feature = "fuzz")]
pub(crate) fn respond_to(
    remote: [u8; PREAMBLE_LEN],
    keys: &FabricKeyring,
    msg1: &[u8],
) -> io::Result<snow::HandshakeState> {
    let keyring = keys.to_psk_keyring();
    cluster_transport::respond_to(&FABRIC_PROFILE, remote, &keyring, msg1)
        .map_err(map_version_mismatch)
}

/// fuzz 种子按单把钥建 initiator 状态，与生产握手共用 prologue 与 builder。
#[cfg(feature = "fuzz")]
pub(crate) fn negotiate(
    remote: [u8; PREAMBLE_LEN],
    key: &crate::fabric::auth::FabricKey,
    role: HandshakeRole,
) -> io::Result<snow::HandshakeState> {
    let psk = PskKey::from_raw(key.noise_psk());
    cluster_transport::negotiate(&FABRIC_PROFILE, remote, &psk, role).map_err(map_version_mismatch)
}

/// 回环 TCP 上完成真实握手的一对加密通道，供只需要已建立 session 的测试使用。
#[cfg(test)]
pub(crate) async fn secure_pair() -> (SecureStream, SecureStream) {
    let key = FabricKeyring::single(crate::fabric::auth::FabricKey::loopback());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let responder_key = key.clone();
    let responder = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        handshake(stream, &responder_key, HandshakeRole::Responder)
            .await
            .unwrap()
    });
    let stream = TcpStream::connect(address).await.unwrap();
    let initiator = handshake(stream, &key, HandshakeRole::Initiator)
        .await
        .unwrap();
    (initiator, responder.await.unwrap())
}

/// 不经 TCP、已完成 NNpsk0 两条消息的一对 snow 握手状态（initiator, responder）。
#[cfg(test)]
pub(crate) fn noise_pair(
    key: &crate::fabric::auth::FabricKey,
) -> (snow::HandshakeState, snow::HandshakeState) {
    cluster_transport::noise_pair(&PskKey::from_raw(key.noise_psk()))
}

/// initiator 到 responder 一个方向的 record 密钥（发送方, 接收方），供 record 层与 session 读写测试使用。
#[cfg(any(test, feature = "fuzz"))]
pub(crate) fn record_key_pair(key: &crate::fabric::auth::FabricKey) -> (RecordKey, RecordKey) {
    cluster_transport::record_key_pair(&PskKey::from_raw(key.noise_psk()))
}
