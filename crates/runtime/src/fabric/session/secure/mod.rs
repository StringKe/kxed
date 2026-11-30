//! Fabric TCP 的加密通道：明文 preamble、Noise NNpsk0 握手，之后全部字节走 record 层。

use crate::fabric::auth::KeySlot;
use std::io;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

mod cipher;
mod handshake;
mod record;
mod resolver;

#[cfg(any(test, feature = "fuzz"))]
pub(crate) use cipher::RecordKey;
use cipher::RecordKeys;
pub(crate) use handshake::handshake;
#[cfg(test)]
pub(crate) use handshake::PROLOGUE_CONTEXT;
#[cfg(feature = "fuzz")]
pub(crate) use handshake::{negotiate, respond_to, MAX_HANDSHAKE_MESSAGE};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use handshake::{preamble, NOISE_PARAMS, PREAMBLE_LEN};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use record::{seal_records, MAX_RECORD_PLAIN};
pub(crate) use record::{RecordReader, RecordWriter};

pub(crate) struct SecureStream {
    reader: RecordReader<OwnedReadHalf>,
    writer: RecordWriter<OwnedWriteHalf>,
    slot: KeySlot,
}

impl SecureStream {
    fn new(stream: TcpStream, keys: RecordKeys, slot: KeySlot) -> Self {
        let (read, write) = stream.into_split();
        Self {
            reader: RecordReader::new(read, keys.recv),
            writer: RecordWriter::new(write, keys.send),
            slot,
        }
    }

    /// 握手认证用的钥；initiator 恒为 `Primary`。
    pub(crate) fn key_slot(&self) -> KeySlot {
        self.slot
    }

    pub(crate) async fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_contiguous(bytes).await
    }

    pub(crate) async fn recv_exact(&mut self, count: usize) -> io::Result<bytes::Bytes> {
        self.reader.read_exact(count).await
    }

    pub(crate) fn split(self) -> (RecordReader<OwnedReadHalf>, RecordWriter<OwnedWriteHalf>) {
        (self.reader, self.writer)
    }
}

/// 回环 TCP 上完成真实握手的一对加密通道，供只需要已建立 session 的测试使用。
#[cfg(test)]
pub(crate) async fn secure_pair() -> (SecureStream, SecureStream) {
    let key =
        crate::fabric::auth::FabricKeyring::single(crate::fabric::auth::FabricKey::loopback());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let responder_key = key.clone();
    let responder = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        handshake(
            stream,
            &responder_key,
            crate::fabric::auth::HandshakeRole::Responder,
        )
        .await
        .unwrap()
    });
    let stream = TcpStream::connect(address).await.unwrap();
    let initiator = handshake(stream, &key, crate::fabric::auth::HandshakeRole::Initiator)
        .await
        .unwrap();
    (initiator, responder.await.unwrap())
}

/// 不经 TCP、已完成 NNpsk0 两条消息的一对 snow 握手状态（initiator, responder）。
#[cfg(any(test, feature = "fuzz"))]
pub(crate) fn noise_pair(
    key: &crate::fabric::auth::FabricKey,
) -> (snow::HandshakeState, snow::HandshakeState) {
    let params: snow::params::NoiseParams = NOISE_PARAMS.parse().unwrap();
    let psk = key.noise_psk();
    let build = || {
        resolver::noise_builder(params.clone())
            .psk(0, &psk)
            .unwrap()
    };
    let mut initiator = build().build_initiator().unwrap();
    let mut responder = build().build_responder().unwrap();
    let (mut message, mut payload) = ([0u8; 1024], [0u8; 1024]);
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
pub(crate) fn record_keys(
    state: &mut snow::HandshakeState,
    role: crate::fabric::auth::HandshakeRole,
) -> (RecordKey, RecordKey) {
    let keys = RecordKeys::from_split(state.dangerously_get_raw_split(), role);
    (keys.send, keys.recv)
}

/// initiator 到 responder 一个方向的 record 密钥（发送方, 接收方），供 record 层与 session 读写测试使用。
#[cfg(any(test, feature = "fuzz"))]
pub(crate) fn record_key_pair(key: &crate::fabric::auth::FabricKey) -> (RecordKey, RecordKey) {
    use crate::fabric::auth::HandshakeRole;
    let (mut initiator, mut responder) = noise_pair(key);
    let (sender, _) = record_keys(&mut initiator, HandshakeRole::Initiator);
    let (_, receiver) = record_keys(&mut responder, HandshakeRole::Responder);
    (sender, receiver)
}
