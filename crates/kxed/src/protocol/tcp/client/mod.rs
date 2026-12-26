//! 出站 TCP 长连多路复用客户端，对称于入站 [`super::TcpService`]。
//! 支持自定义 codec、滑动窗口、迟到响应宽限、`NotSent`/`Unknown` 区分、退避重连与优雅退登钩子。

mod io_loop;
mod managed;
mod options;
mod session;
#[cfg(test)]
mod tests;
mod writer;

pub use managed::TcpClient;
pub use options::{
    TcpClientError, TcpClientOptions, TcpFrameCorrelator, TcpLateResponse, TcpReconnectPolicy,
    TcpSubmitOutcome,
};
pub use session::TcpClientSession;
pub use writer::TcpSessionWriter;
