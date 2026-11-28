//! `ResidentService` 的排空、停用屏障与 actor 任务回收。

use super::ResidentService;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::watch;

/// `wait_drained` 的轮询间隔，有界预算构成该等待的硬上限。
const DRAIN_POLL: Duration = Duration::from_millis(5);

impl Drop for ResidentService {
    fn drop(&mut self) {
        self.drain();
    }
}

impl ResidentService {
    /// 运行期是否已进入关闭状态。
    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// 供后台接管握手与通知转发任务订阅的关闭信号，触发后停止访问 Fabric 与 `AppState`。
    pub(crate) fn closed_signal(&self) -> watch::Receiver<bool> {
        self.closed.subscribe()
    }

    /// 排空第一阶段：停止接纳新的冷激活与接管握手，已激活实体继续处理请求直至调用 [`Self::drain`]。
    pub fn begin_drain(&self) {
        self.admitting.store(false, Ordering::Release);
    }

    /// 冷激活准入开关，`route()` 在本地无 slot 的分支上读取。
    pub(crate) fn is_admitting(&self) -> bool {
        self.admitting.load(Ordering::Acquire)
    }

    /// 幂等广播关停信号并立即返回；各激活实体由各自的 actor 任务异步执行 `deactivate`。
    pub fn drain(&self) {
        self.begin_drain();
        self.placement.close_subscriptions();
        if !self.closed.send_replace(true) {
            self.table.notify_shutdown_all();
        }
    }

    /// 在 `budget` 时限内等待全部本地激活实体完成停用；超时返回 `false`。
    pub async fn wait_drained(&self, budget: Duration) -> bool {
        tokio::time::timeout(budget, async {
            while self.table.active() != 0 {
                tokio::time::sleep(DRAIN_POLL).await;
            }
        })
        .await
        .is_ok()
    }

    /// 请求强制取消全部在册 actor 任务；需配合 [`Self::join_actors`] 等待任务析构完毕。
    pub fn abort_actors(&self) {
        self.table.abort_actors();
    }

    /// 在 `budget` 时限内等待全部 actor 与后台任务析构完毕；超时返回 `false`。
    pub async fn join_actors(&self, budget: Duration) -> bool {
        self.table.join_actors(budget).await
    }

    /// 关闭运行期并触发本地实体排空，等同于 [`Self::drain`]。
    pub fn shutdown(&self) {
        self.drain();
    }
}
