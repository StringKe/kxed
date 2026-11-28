use crate::protocol::accept::peer_failed;
use tokio::io::AsyncWrite;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

/// 业务 TCP writer 的写半边：空闲时要能探测对端是否已失败（keepalive 超时或 RST）。
pub(crate) trait TcpWriteHalf: AsyncWrite + Unpin + Send + 'static {
    fn peer_failed(&self) -> bool;
}

impl TcpWriteHalf for OwnedWriteHalf {
    fn peer_failed(&self) -> bool {
        peer_failed(self.as_ref())
    }
}

/// 收尾时把读写半边合回 socket，交给 lingering close。
pub(crate) trait TcpHalves: Send + 'static {
    type Read: tokio::io::AsyncRead + Unpin + Send + 'static;
    type Write: TcpWriteHalf;

    fn rejoin(read: Self::Read, write: Self::Write) -> Option<TcpStream>;
}

pub(crate) struct PlainHalves;

impl TcpHalves for PlainHalves {
    type Read = OwnedReadHalf;
    type Write = OwnedWriteHalf;

    fn rejoin(read: OwnedReadHalf, write: OwnedWriteHalf) -> Option<TcpStream> {
        read.reunite(write).ok()
    }
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
pub(crate) use tls::{split_tls, TlsHalves};

#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod tls {
    use super::{TcpHalves, TcpWriteHalf};
    use socket2::SockRef;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncWrite, ReadHalf, WriteHalf};
    use tokio::net::TcpStream;
    use tokio_rustls::server::TlsStream;

    /// TLS 写半边拿不到 `&TcpStream`，握手后复制一个 fd 只用于 `take_error`；
    /// 它随写半边一起释放，不让 socket 比连接活得更久。
    pub(crate) struct TlsWrite {
        half: WriteHalf<TlsStream<TcpStream>>,
        probe: socket2::Socket,
    }

    impl TcpWriteHalf for TlsWrite {
        fn peer_failed(&self) -> bool {
            !matches!(self.probe.take_error(), Ok(None))
        }
    }

    impl AsyncWrite for TlsWrite {
        fn poll_write(
            self: Pin<&mut Self>,
            context: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.get_mut().half).poll_write(context, buf)
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            context: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.get_mut().half).poll_flush(context)
        }

        fn poll_shutdown(
            self: Pin<&mut Self>,
            context: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.get_mut().half).poll_shutdown(context)
        }
    }

    pub(crate) struct TlsHalves;

    impl TcpHalves for TlsHalves {
        type Read = ReadHalf<TlsStream<TcpStream>>;
        type Write = TlsWrite;

        fn rejoin(read: Self::Read, write: TlsWrite) -> Option<TcpStream> {
            let TlsWrite { half, probe } = write;
            drop(probe);
            Some(read.unsplit(half).into_inner().0)
        }
    }

    pub(crate) fn split_tls(
        stream: TlsStream<TcpStream>,
    ) -> std::io::Result<(ReadHalf<TlsStream<TcpStream>>, TlsWrite)> {
        let probe = SockRef::from(stream.get_ref().0).try_clone()?;
        let (read, half) = tokio::io::split(stream);
        Ok((read, TlsWrite { half, probe }))
    }
}
