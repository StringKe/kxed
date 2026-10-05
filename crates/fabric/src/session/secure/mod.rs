//! Fabric TCP 的加密通道：明文 preamble、Noise NNpsk0 握手，之后全部字节走 record 层。

use crate::auth::KeySlot;
use snow::StatelessTransportState;
use std::io;
use std::sync::Arc;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

mod handshake;
mod record;

pub(crate) use handshake::handshake;
#[cfg(test)]
pub(crate) use handshake::PROLOGUE_CONTEXT;
#[cfg(feature = "fuzz")]
pub(crate) use handshake::{negotiate, MAX_HANDSHAKE_MESSAGE};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use handshake::{preamble, NOISE_PARAMS, PREAMBLE_LEN};
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use record::{seal_records, MAX_RECORD_PLAIN};
pub(crate) use record::{RecordReader, RecordWriter};

/// reader 与 writer 各自持有方向计数器，只共享无状态的 transport。
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<StatelessTransportState>();
};

pub(crate) struct SecureStream {
    reader: RecordReader<OwnedReadHalf>,
    writer: RecordWriter<OwnedWriteHalf>,
    slot: KeySlot,
}

impl SecureStream {
    fn new(stream: TcpStream, transport: StatelessTransportState, slot: KeySlot) -> Self {
        let transport = Arc::new(transport);
        let (read, write) = stream.into_split();
        Self {
            reader: RecordReader::new(read, transport.clone()),
            writer: RecordWriter::new(write, transport),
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
    let key = crate::auth::FabricKeyring::single(crate::auth::FabricKey::loopback());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let responder_key = key.clone();
    let responder = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        handshake(
            stream,
            &responder_key,
            crate::auth::HandshakeRole::Responder,
        )
        .await
        .unwrap()
    });
    let stream = TcpStream::connect(address).await.unwrap();
    let initiator = handshake(stream, &key, crate::auth::HandshakeRole::Initiator)
        .await
        .unwrap();
    (initiator, responder.await.unwrap())
}

/// 不经 TCP 的一对已完成握手的 transport，供 record 层与 session 读写测试使用。
#[cfg(any(test, feature = "fuzz"))]
pub(crate) fn transport_pair(
    key: &crate::auth::FabricKey,
) -> (Arc<StatelessTransportState>, Arc<StatelessTransportState>) {
    let params: snow::params::NoiseParams = NOISE_PARAMS.parse().unwrap();
    let psk = key.noise_psk();
    let build = || snow::Builder::new(params.clone()).psk(0, &psk).unwrap();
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
    (
        Arc::new(initiator.into_stateless_transport_mode().unwrap()),
        Arc::new(responder.into_stateless_transport_mode().unwrap()),
    )
}
