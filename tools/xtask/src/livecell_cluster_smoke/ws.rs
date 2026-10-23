//! Livecell push/broadcast 需要证明能真实跨进程扇出到另一个进程持有的连接，这里把共享的
//! 阻塞 WebSocket 客户端收敛成 smoke 断言只需要的文本收发接口。

use crate::protocol::ws_client::WsClient as SharedClient;
use anyhow::Result;
use std::time::Duration;

/// 跨进程 relay 要等 Fabric 转发，超时比 protocol smoke 的握手阶段更宽。
const TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct WsClient {
    inner: SharedClient,
}

impl WsClient {
    pub(super) fn connect(port: u16, path: &str) -> Result<Self> {
        let inner = SharedClient::connect("127.0.0.1", port, "127.0.0.1", path, TIMEOUT)?;
        Ok(Self { inner })
    }

    /// 登录用户的页面只接受带同一身份的握手。
    pub(super) fn connect_as(port: u16, path: &str, bearer: &str) -> Result<Self> {
        let inner = SharedClient::connect_with_bearer(
            "127.0.0.1",
            port,
            "127.0.0.1",
            path,
            Some(bearer),
            TIMEOUT,
        )?;
        Ok(Self { inner })
    }

    pub(super) fn send_text(&mut self, text: &str) -> Result<()> {
        self.inner.send_text(text)
    }

    pub(super) fn recv_text(&mut self) -> Result<String> {
        self.inner.recv()?.into_text()
    }
}
