//! 握手阶段的子协议：回显给客户端的选中项，以及客户端声明的完整列表（适配器从中取 `bearer.<token>`）。

use super::Ws;
use std::sync::Arc;

impl Ws {
    /// host 记下握手时回显给客户端的 `Sec-WebSocket-Protocol`。
    pub fn with_protocol(mut self, protocol: Option<Arc<str>>) -> Self {
        self.protocol = protocol;
        self
    }

    /// 握手协商出的子协议；路由没有声明子协议或客户端没有请求其中任何一个时为 `None`。
    pub fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }

    /// host 记下握手请求里客户端声明的全部 `Sec-WebSocket-Protocol`：适配器从这里取 `bearer.<token>`，浏览器 WebSocket 无法设 `Authorization` 头。
    pub fn with_handshake_protocols(mut self, protocols: Vec<Arc<str>>) -> Self {
        self.handshake_protocols = Arc::from(protocols);
        self
    }

    /// 握手请求声明的子协议，按客户端给出的顺序。
    pub fn handshake_protocols(&self) -> &[Arc<str>] {
        &self.handshake_protocols
    }

    /// `bearer.<token>` 形式的 Bearer 凭据；解析成身份要经 `BearerResolution`。
    pub fn bearer_token(&self) -> Option<&str> {
        self.handshake_protocols.iter().find_map(|protocol| {
            protocol
                .strip_prefix("bearer.")
                .filter(|token| !token.is_empty())
        })
    }
}
