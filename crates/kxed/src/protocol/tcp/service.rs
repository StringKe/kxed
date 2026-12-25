use super::{MAX_TCP_PAYLOAD, Tcp, codec};
use crate::AppErr;
use crate::server::TcpFn;
use bytes::{Bytes, BytesMut};
use kxed_core::http::StatusCode;
use std::fmt::Display;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_util::codec::{Decoder, Encoder};

/// 默认分帧 `u32le payload_length | payload` 的单帧 wire 上限。
pub(crate) const DEFAULT_MAX_FRAME_LEN: usize = MAX_TCP_PAYLOAD + 4;

/// 一个具名业务 TCP 监听：handler 每条连接调用一次，交给 `App::tcp(name, service)`。
/// 不调用 [`TcpService::with_codec`] 时按 `u32le payload_length | payload` 分帧，与 `LengthDelimitedCodec::builder().little_endian().length_field_type::<u32>()` 的 wire 相同。
/// ```no_run
/// use kxed::net::codec::LengthDelimitedCodec;
/// use kxed::net::{Tcp, TcpService};
/// use kxed::prelude::*;
///
/// async fn echo(mut socket: Tcp) -> Result<(), AppErr> {
///     while let Some(frame) = socket.recv().await? {
///         socket.send_bytes(frame)?;
///     }
///     Ok(())
/// }
///
/// let short_prefix = || LengthDelimitedCodec::builder().length_field_length(2).new_codec();
/// let _app = App::new().tcp("echo", TcpService::new(echo).with_codec(short_prefix));
/// ```
pub struct TcpService {
    pub(crate) handler: TcpFn,
    pub(crate) framer: Option<Arc<dyn TcpFramer>>,
    pub(crate) max_frame_len: usize,
    pub(crate) bind: Option<SocketAddr>,
}

impl TcpService {
    pub fn new<H, Fut>(handler: H) -> Self
    where
        H: Fn(Tcp) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        Self {
            handler: Arc::new(move |socket| Box::pin(handler(socket))),
            framer: None,
            max_frame_len: DEFAULT_MAX_FRAME_LEN,
            bind: None,
        }
    }

    /// 承载 procedure 的 TCP 服务：首帧 `auth`（Bearer），之后每帧一个调用，回帧是 procedure 的 `Frame`。
    /// 帧是 CBOR，形状与 `/_rpc/ws` 相同，见 [SPEC 第 4.2 节](../../../docs/reference/SPEC.md#42-对外传输-_rpc)。
    #[must_use]
    pub fn procedures() -> Self {
        Self::new(crate::protocol::tcp::procedures::serve)
    }

    /// 换用 tokio-util codec。`factory` 每条连接调用两次，读写各持一个实例；
    /// 解码出的单帧 payload 仍不超过 `MAX_TCP_PAYLOAD`，读缓冲按 [`TcpService::with_max_frame_len`] 截断。
    #[must_use]
    pub fn with_codec<C, F>(mut self, factory: F) -> Self
    where
        F: Fn() -> C + Send + Sync + 'static,
        C: Decoder + Encoder<Bytes> + Send + 'static,
        <C as Decoder>::Item: Into<Bytes>,
        <C as Decoder>::Error: Display,
    {
        self.framer = Some(Arc::new(CodecFramer(factory)));
        self
    }

    /// 单帧 wire 长度上限（含分帧开销），读缓冲与编码输出都受它约束；缺省 `MAX_TCP_PAYLOAD + 4`。
    #[must_use]
    pub fn with_max_frame_len(mut self, len: usize) -> Self {
        self.max_frame_len = len;
        self
    }

    /// 显式监听地址，优先于 `server.tcp.listeners.<name>.bind` 与 `server.tcp.bind`。
    #[must_use]
    pub fn with_bind_addr(mut self, addr: SocketAddr) -> Self {
        self.bind = Some(addr);
        self
    }
}

/// 每条连接的读写编解码器工厂；默认分帧不经过它，写端走批量写的快速路径。
pub(crate) trait TcpFramer: Send + Sync + 'static {
    fn decoder(&self) -> Box<dyn TcpDecoder>;

    fn encoder(&self) -> Box<dyn TcpEncoder>;
}

/// `decode` 每次最多消耗一个 frame；`Ok(None)` 表示需要更多 bytes。
pub(crate) trait TcpDecoder: Send + 'static {
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr>;
}

pub(crate) trait TcpEncoder: Send + 'static {
    fn encode(
        &mut self,
        payload: Bytes,
        destination: &mut BytesMut,
    ) -> std::result::Result<(), AppErr>;
}

/// 默认的 `u32le payload_length | payload` 解码。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LengthPrefix;

impl TcpDecoder for LengthPrefix {
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
        codec::decode_frame(source)
            .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

struct CodecFramer<F>(F);

struct CodecHalf<C>(C);

impl<C, F> TcpFramer for CodecFramer<F>
where
    F: Fn() -> C + Send + Sync + 'static,
    C: Decoder + Encoder<Bytes> + Send + 'static,
    <C as Decoder>::Item: Into<Bytes>,
    <C as Decoder>::Error: Display,
{
    fn decoder(&self) -> Box<dyn TcpDecoder> {
        Box::new(CodecHalf((self.0)()))
    }

    fn encoder(&self) -> Box<dyn TcpEncoder> {
        Box::new(CodecHalf((self.0)()))
    }
}

impl<C> TcpDecoder for CodecHalf<C>
where
    C: Decoder + Send + 'static,
    C::Item: Into<Bytes>,
    C::Error: Display,
{
    fn decode(&mut self, source: &mut BytesMut) -> std::result::Result<Option<Bytes>, AppErr> {
        self.0
            .decode(source)
            .map(|frame| frame.map(Into::into))
            .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

impl<C> TcpEncoder for CodecHalf<C>
where
    C: Encoder<Bytes> + Send + 'static,
{
    fn encode(
        &mut self,
        payload: Bytes,
        destination: &mut BytesMut,
    ) -> std::result::Result<(), AppErr> {
        // codec 的错误文本可能带业务数据，日志只按状态码记录，不回显正文。
        self.0
            .encode(payload, destination)
            .map_err(|_| AppErr::wiring("TCP codec failed to encode a frame"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{CallFailure, FailureClass};

    struct Refuses;

    impl Encoder<Bytes> for Refuses {
        type Error = std::io::Error;

        fn encode(&mut self, _: Bytes, _: &mut BytesMut) -> std::io::Result<()> {
            Err(std::io::Error::other("refused"))
        }
    }

    #[test]
    fn a_codec_encode_failure_is_settled_and_not_executed() {
        let mut destination = BytesMut::new();
        let error = CodecHalf(Refuses)
            .encode(Bytes::from_static(b"frame"), &mut destination)
            .unwrap_err();
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(!error.may_have_executed());
    }
}
