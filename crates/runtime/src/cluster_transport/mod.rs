//! 集群节点间的加密 TCP 帧传输（Noise NNpsk0 + AES-256-GCM record 层 + 长度前缀帧 + 对等连接池）。
//! 供 `kxed-runtime::fabric` 与 `kxed-plugins::consensus` 共用。

mod cipher;
mod handshake;
mod pool;
mod record;
mod resolver;

use bytes::Bytes;
use std::io;
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

pub use cipher::{HandshakeRole, RecordKey, RecordKeys, TAG_LEN};
pub use handshake::{
    HandshakeProfile, KeySlot, MAX_HANDSHAKE_MESSAGE, NOISE_PARAMS, PREAMBLE_LEN, PskKey,
    PskKeyring, VersionMismatchError, handshake,
};
#[cfg(feature = "fuzz")]
pub use handshake::{negotiate, respond_to};
pub use pool::PeerStreamPool;
#[cfg(any(test, feature = "fuzz"))]
pub use record::seal_records;
pub use record::{MAX_RECORD_PLAIN, RecordBatchWriter, RecordReader, RecordWriter};

/// 已完成 Noise NNpsk0 认证握手的加密 TCP 双向通道。
pub struct SecureStream {
    reader: RecordReader<OwnedReadHalf>,
    writer: RecordWriter<OwnedWriteHalf>,
    slot: KeySlot,
}

impl SecureStream {
    pub(crate) fn new(stream: TcpStream, keys: RecordKeys, slot: KeySlot) -> Self {
        let (read, write) = stream.into_split();
        Self {
            reader: RecordReader::new(read, keys.recv),
            writer: RecordWriter::new(write, keys.send),
            slot,
        }
    }

    /// 握手认证命中的密钥槽位；Initiator 恒为 `KeySlot::Primary`。
    pub fn key_slot(&self) -> KeySlot {
        self.slot
    }

    /// 连续写入一段明文字节（自动封装为加密 record）。
    pub async fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_contiguous(bytes).await
    }

    /// 精确读取 `count` 字节已解密明文。
    pub async fn recv_exact(&mut self, count: usize) -> io::Result<Bytes> {
        self.reader.read_exact(count).await
    }

    /// 写入一条带 `u32` LE 长度前缀的加密帧。
    pub async fn send_frame(&mut self, payload: &[u8], max_frame_bytes: usize) -> io::Result<()> {
        self.writer
            .write_length_prefixed(payload, max_frame_bytes)
            .await
    }

    /// 读取一条带 `u32` LE 长度前缀的加密帧。
    pub async fn recv_frame(&mut self, max_frame_bytes: usize) -> io::Result<Bytes> {
        self.reader.read_length_prefixed(max_frame_bytes).await
    }

    /// 拆分为独立读半部与写半部，供全双工会话循环使用。
    pub fn split(self) -> (RecordReader<OwnedReadHalf>, RecordWriter<OwnedWriteHalf>) {
        (self.reader, self.writer)
    }
}

/// 不经 TCP、已完成 NNpsk0 两条消息的一对 snow 握手状态（initiator, responder），供测试与 fuzz 使用。
#[cfg(any(test, feature = "fuzz"))]
pub fn noise_pair(key: &PskKey) -> (snow::HandshakeState, snow::HandshakeState) {
    let params: snow::params::NoiseParams = NOISE_PARAMS.parse().unwrap();
    let build = || {
        resolver::noise_builder(params.clone())
            .psk(0, key.as_bytes())
            .unwrap()
    };
    let mut initiator = build().build_initiator().unwrap();
    let mut responder = build().build_responder().unwrap();
    let (mut message, mut payload) = (
        vec![0u8; MAX_HANDSHAKE_MESSAGE],
        vec![0u8; MAX_HANDSHAKE_MESSAGE],
    );
    let len = initiator.write_message(&[], &mut message).unwrap();
    responder
        .read_message(&message[..len], &mut payload)
        .unwrap();
    let len = responder.write_message(&[], &mut message).unwrap();
    initiator
        .read_message(&message[..len], &mut payload)
        .unwrap();
    (initiator, responder)
}

/// 已完成握手的一方按生产路径取出的 record 密钥（发送, 接收）。
#[cfg(any(test, feature = "fuzz"))]
pub fn record_keys(
    state: &mut snow::HandshakeState,
    role: HandshakeRole,
) -> (RecordKey, RecordKey) {
    let keys = RecordKeys::from_split(state.dangerously_get_raw_split(), role);
    (keys.send, keys.recv)
}

/// initiator 到 responder 一个方向的 record 密钥（发送方, 接收方）。
#[cfg(any(test, feature = "fuzz"))]
pub fn record_key_pair(key: &PskKey) -> (RecordKey, RecordKey) {
    let (mut initiator, mut responder) = noise_pair(key);
    let (sender, _) = record_keys(&mut initiator, HandshakeRole::Initiator);
    let (_, receiver) = record_keys(&mut responder, HandshakeRole::Responder);
    (sender, receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn pool_reuses_connection_and_rejects_wrong_psk() {
        let profile = HandshakeProfile::new(*b"KXCT", 1, b"kxed-cluster-transport-test");
        let good_key = PskKey::from_material("test-psk", b"secret-good");
        let bad_key = PskKey::from_material("test-psk", b"secret-bad");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_ring = PskKeyring::single(good_key.clone());
        let server = tokio::spawn(async move {
            let mut accepted = 0usize;
            while accepted < 2 {
                let (stream, _) = listener.accept().await.unwrap();
                accepted += 1;
                let ring = server_ring.clone();
                tokio::spawn(async move {
                    let Ok(mut secure) =
                        handshake(stream, &profile, &ring, HandshakeRole::Responder).await
                    else {
                        return;
                    };
                    while let Ok(req) = secure.recv_frame(1024).await {
                        let mut resp = b"echo:".to_vec();
                        resp.extend_from_slice(&req);
                        if secure.send_frame(&resp, 1024).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let pool = PeerStreamPool::new(profile, PskKeyring::single(good_key), 1024);
        let r1 = pool
            .request(1u64, addr, b"hello", std::time::Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(&r1[..], b"echo:hello");
        // 第二次请求复用同一条连接（server 只 accept 了 1 次成功连接）
        let r2 = pool
            .request(1u64, addr, b"world", std::time::Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(&r2[..], b"echo:world");

        let bad_pool = PeerStreamPool::new(profile, PskKeyring::single(bad_key), 1024);
        let err = bad_pool
            .request(2u64, addr, b"rogue", std::time::Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        server.await.unwrap();
    }
}
