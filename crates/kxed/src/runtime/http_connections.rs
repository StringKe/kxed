use super::types::Runtime;
use std::time::Instant;

impl Runtime {
    /// 停机时 HTTP 连接的收口：permit、socket、handler 与 streaming body 都挂在连接 future 上，accept 循环退出后必须单独等它们释放。
    /// 返回 true 表示 deadline 内没有自然收敛，已经改用取消收口。
    /// `on_cancel` 在取消之后、最终等待之前执行，调用方用它同时 abort 其余任务，不让它们排在这段等待后面。
    pub(crate) async fn drain_http_connections(
        &self,
        deadline: Instant,
        on_cancel: impl FnOnce(),
    ) -> bool {
        self.http_connections.close();
        if tokio::time::timeout_at(deadline.into(), self.http_connections.wait())
            .await
            .is_ok()
        {
            return false;
        }
        self.cancel_http_connections();
        on_cancel();
        // 取消之后仍然要等 tracker 空：取消只是让连接 future 在下一个 await 点返回，
        // 不等于此刻 socket 与 permit 已经归还。
        self.http_connections.wait().await;
        true
    }

    /// 取消等价于在同一个 await 点 drop 连接 future：socket 关闭，handler 与 body 一起释放。
    pub(crate) fn cancel_http_connections(&self) {
        self.http_connection_cancel.cancel();
        self.http_connections.close();
    }
}
