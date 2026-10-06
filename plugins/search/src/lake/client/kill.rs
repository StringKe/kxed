//! 查询结束或提前停止时访问 `final_uri` 或 `kill_uri`，在服务端释放查询资源。

use super::wire::page_path;
use super::{LakeClient, ENGINE};
use reqwest::Method;
use serde_json::Value;
use std::time::{Duration, Instant};

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

impl LakeClient {
    /// 释放失败只记日志：服务端在 `http_handler_result_timeout_secs` 无轮询后自行回收。
    pub(super) async fn release(&self, uri: Option<&str>, node: Option<&str>) {
        let Some(path) = uri.and_then(|uri| page_path(uri).ok()) else {
            return;
        };
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        let Ok(builder) = self.builder(Method::GET, path, node, deadline) else {
            return;
        };
        if self
            .http
            .raw::<Value>(builder, "query release")
            .await
            .is_err()
        {
            tracing::debug!(engine = ENGINE, "lake query release failed");
        }
    }
}

/// 调用方在提交成功后丢弃查询 future 时，服务端查询仍在运行直到 `max_execute_time_in_seconds`；
/// 未显式释放就被 drop 时在当前 runtime 上补发有期限的 kill。
pub(super) struct KillGuard<'a> {
    pub(super) client: &'a LakeClient,
    pub(super) kill: Option<String>,
    pub(super) node: Option<String>,
}

impl KillGuard<'_> {
    pub(super) async fn release(&mut self, uri: Option<&str>) {
        self.client.release(uri, self.node.as_deref()).await;
        self.kill = None;
    }
}

impl Drop for KillGuard<'_> {
    fn drop(&mut self) {
        let Some(kill) = self.kill.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let client = self.client.clone();
        let node = self.node.take();
        runtime.spawn(async move { client.release(Some(&kill), node.as_deref()).await });
    }
}
