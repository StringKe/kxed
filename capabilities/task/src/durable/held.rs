use super::failure;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{TaskLease, TaskStore};
use futures_util::future::join_all;
use std::future::Future;
use std::sync::Arc;
use tokio_util::task::TaskTracker;

/// dispatcher 已领取、尚未结算或释放的租约。dispatcher 因非暂时错误退出、或被兄弟任务的错误与停机 abort
/// 丢弃时一并交还，否则这些记录要空占一整个租期才能被其他进程接管。
pub(super) struct Held {
    shared: Arc<RuntimeShared>,
    store: Arc<dyn TaskStore>,
    leases: Vec<TaskLease>,
    /// 析构时的交还登记在这里，shutdown 等它们结束后才让调用方关闭存储。
    releases: TaskTracker,
}

impl Held {
    pub fn new(
        shared: Arc<RuntimeShared>,
        store: Arc<dyn TaskStore>,
        releases: TaskTracker,
    ) -> Self {
        Self {
            shared,
            store,
            leases: Vec::new(),
            releases,
        }
    }

    pub fn hold(&mut self, lease: Option<TaskLease>) {
        self.leases.extend(lease);
    }

    pub fn forget(&mut self, lease: Option<TaskLease>) {
        if let Some(index) =
            lease.and_then(|lease| self.leases.iter().position(|held| *held == lease))
        {
            self.leases.swap_remove(index);
        }
    }

    /// 调用方先丢弃在飞执行（撤销本地租约并取消 entry），再调用这里交还它们领到的租约。
    pub async fn release(mut self) {
        let leases = std::mem::take(&mut self.leases);
        release_all(&self.shared, &*self.store, leases).await;
    }

    /// 登记后并发释放，完成时交回这批租约供调用方 `forget`；中途被丢弃时仍由登记兜底。
    /// 释放完成前计入 inflight：drain 中途到达的领取在这里交还，`drain_for` 返回时租约必须已交还。
    pub fn release_later(
        &mut self,
        leases: Vec<TaskLease>,
    ) -> impl Future<Output = Vec<TaskLease>> + Send + 'static {
        self.leases.extend(leases.iter().copied());
        let (shared, store) = (self.shared.clone(), self.store.clone());
        let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
        async move {
            let _in_flight = inflight;
            release_all(&shared, &*store, leases.clone()).await;
            leases
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let leases = std::mem::take(&mut self.leases);
        if leases.is_empty() {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (shared, store) = (self.shared.clone(), self.store.clone());
            let release = async move { release_all(&shared, &*store, leases).await };
            self.releases.spawn_on(release, &runtime);
        }
    }
}

/// 并发交还；每次 release 受 `control_timeout` 约束，整体同样有界。
async fn release_all(shared: &RuntimeShared, store: &dyn TaskStore, leases: Vec<TaskLease>) {
    join_all(
        leases
            .into_iter()
            .map(|lease| failure::release(shared, store, lease)),
    )
    .await;
}
