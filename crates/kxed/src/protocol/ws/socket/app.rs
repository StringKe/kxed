use crate::App;

impl App {
    /// 原生协议层的 WebSocket 路由表经这里挂载，连接准入、配额、排空与帧上限沿用 `ws` 的路径。
    /// 业务事件写成 procedure 加类型化推送，`relay` 只把客户端原样给的载荷转给同 topic 的其他连接。
    /// ```no_run
    /// use kxed::prelude::*;
    ///
    /// #[event]
    /// struct SendMessage {
    ///     text: String,
    /// }
    ///
    /// # fn app() -> App {
    /// App::new()
    ///     .socket("/ws", Socket::new().relay::<SendMessage>("room.{room}"))
    /// # }
    /// ```
    /// 同名事件与非法模式记进启动错误，`start` 失败并给出原因。
    pub fn socket(mut self, path: &str, mut socket: super::Socket) -> Self {
        let errors = std::mem::take(&mut socket.errors);
        if errors.is_empty() {
            self.router.socket(path, socket);
        } else {
            self.startup_errors.extend(errors);
        }
        self
    }
}
