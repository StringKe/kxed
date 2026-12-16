use std::fmt;
use std::hash::Hash;
use std::net::SocketAddr;
use std::time::Duration;

use bytes::Bytes;

use super::super::MAX_UDP_PAYLOAD;

/// UDP 请求-响应编解码与关联 ID 提取契约。
pub trait UdpRpcCodec<Req, Resp>: Send + Sync + 'static {
    type Id: Eq + Hash + Clone + Send + Sync + 'static;

    fn encode(&self, id: &Self::Id, request: &Req) -> Result<Bytes, String>;

    fn decode(&self, datagram: &[u8]) -> Result<(Self::Id, Resp), String>;
}

/// 出站 UDP 请求-响应客户端选项。
#[derive(Clone, Debug)]
pub struct UdpRpcOptions {
    pub local_bind: Option<SocketAddr>,
    pub resend_interval: Duration,
    pub max_attempts: u32,
    pub max_datagram_bytes: usize,
    pub max_in_flight: usize,
}

impl Default for UdpRpcOptions {
    fn default() -> Self {
        Self {
            local_bind: None,
            resend_interval: Duration::from_millis(500),
            max_attempts: 6,
            max_datagram_bytes: MAX_UDP_PAYLOAD,
            max_in_flight: 1024,
        }
    }
}

impl UdpRpcOptions {
    #[must_use]
    pub fn with_local_bind(mut self, addr: SocketAddr) -> Self {
        self.local_bind = Some(addr);
        self
    }

    #[must_use]
    pub fn with_resend_interval(mut self, interval: Duration) -> Self {
        self.resend_interval = interval.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = attempts.max(1);
        self
    }

    #[must_use]
    pub fn with_max_datagram_bytes(mut self, bytes: usize) -> Self {
        self.max_datagram_bytes = bytes.clamp(64, 65_536);
        self
    }

    #[must_use]
    pub fn with_max_in_flight(mut self, max_in_flight: usize) -> Self {
        self.max_in_flight = max_in_flight.max(1);
        self
    }
}

/// 出站 UDP 请求-响应客户端错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum UdpRpcError {
    Io(std::io::Error),
    Codec(String),
    DatagramTooLarge { actual: usize, limit: usize },
    DuplicateCorrelationId,
    Timeout { attempts: u32, waited: Duration },
    Closed,
}

impl fmt::Display for UdpRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "udp rpc io error: {error}"),
            Self::Codec(error) => write!(f, "udp rpc codec error: {error}"),
            Self::DatagramTooLarge { actual, limit } => {
                write!(f, "udp rpc datagram size {actual} exceeds limit {limit}")
            }
            Self::DuplicateCorrelationId => {
                f.write_str("udp rpc duplicate in-flight correlation id")
            }
            Self::Timeout { attempts, waited } => {
                write!(
                    f,
                    "udp rpc timed out after {attempts} attempts ({waited:?})"
                )
            }
            Self::Closed => f.write_str("udp rpc client closed"),
        }
    }
}

impl std::error::Error for UdpRpcError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for UdpRpcError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
