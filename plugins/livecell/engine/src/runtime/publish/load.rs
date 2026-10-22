//! `MountCtx::load_async` 的后台执行：future 完成后与 `publish` 走同一条 `info` 路径，只投给登记它的那一页。

use super::super::{unwind, LivecellRuntime, PageState, RuntimeInner};
use super::{Origin, TopicMessage, Turn};
use crate::live::AsyncLoad;
use std::sync::Arc;
use tokio::task::AbortHandle;

/// 一页上还在后台执行的加载。页面摘除或 page 状态释放时取消，future 不比页面活得久。
#[derive(Default)]
pub(in crate::runtime) struct PageLoads {
    tasks: Vec<AbortHandle>,
    /// 加载结果渲染时本页还没有 WebSocket 接收推送，这份变化要在下一次 connect 回执里补上。
    unsent: bool,
}

impl PageLoads {
    pub(in crate::runtime) fn abort(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }

    pub(in crate::runtime) fn is_unsent(&self) -> bool {
        self.unsent
    }

    pub(in crate::runtime) fn mark_sent(&mut self) {
        self.unsent = false;
    }

    fn mark_unsent(&mut self) {
        self.unsent = true;
    }
}

impl Drop for PageLoads {
    fn drop(&mut self) {
        self.abort();
    }
}

impl LivecellRuntime {
    /// 在 page 登记进 page 表的同一把锁内调用：完成得再快的加载也只会在登记之后查到这一页。
    pub(in crate::runtime) fn start_loads(&self, page: &str, loads: Vec<AsyncLoad>) -> PageLoads {
        let tasks = loads
            .into_iter()
            .map(|load| {
                let runtime = self.clone();
                let page = page.to_string();
                tokio::spawn(async move { runtime.complete_load(page, load).await }).abort_handle()
            })
            .collect();
        PageLoads {
            tasks,
            unsent: false,
        }
    }

    async fn complete_load(&self, page: String, load: AsyncLoad) {
        let AsyncLoad { key, future } = load;
        let payload = match unwind::guarded(future).await {
            Ok(Ok(payload)) => payload,
            Ok(Err(error)) => {
                tracing::warn!(target: "kxed::livecell", page = %page, key = %key, error = %error, "livecell async load result does not serialize; the page keeps its current state");
                return;
            }
            Err(_) => {
                tracing::error!(target: "kxed::livecell", page = %page, key = %key, "livecell async load panicked; the page keeps its current state");
                return;
            }
        };
        let cell = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(&page)
            .cloned();
        let Some(cell) = cell else {
            return;
        };
        let turn = Turn::queue(&cell);
        let message = Arc::new(TopicMessage::new("", key, payload));
        self.deliver_info(page, cell, turn, message, Origin::Load)
            .await;
    }
}

impl RuntimeInner {
    /// 与 connect 同在页锁内判定：connect 订阅推送通道与登记连接都在持页锁时完成，两边不会互相错过。
    pub(super) fn note_unsent_load(&self, page: &str, state: &mut PageState) {
        let connected = self
            .sessions
            .lock()
            .expect("Livecell sessions")
            .get(&state.session)
            .and_then(|session| session.pages.get(page))
            .is_some_and(|lease| lease.active_connections > 0);
        if !connected {
            state.loads.mark_unsent();
        }
    }
}
