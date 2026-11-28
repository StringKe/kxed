use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 控制面并发闸门：后台读仅使用 `shared` 许可，前台读取与取消额外享有 1 个预留许可（总许可数为 1 时前后台共用该许可）。
#[derive(Clone)]
pub(super) struct ControlGate {
    pub(super) shared: Arc<Semaphore>,
    reserved: Option<Arc<Semaphore>>,
}

impl ControlGate {
    pub(super) fn new(permits: usize) -> Self {
        let reserved = (permits > 1).then(|| Arc::new(Semaphore::new(1)));
        let shared = permits.max(1) - usize::from(reserved.is_some());
        Self {
            shared: Arc::new(Semaphore::new(shared)),
            reserved,
        }
    }

    pub(super) async fn foreground(&self) -> Option<OwnedSemaphorePermit> {
        let Some(reserved) = &self.reserved else {
            return self.background().await;
        };
        tokio::select! {
            biased;
            permit = self.shared.clone().acquire_owned() => permit.ok(),
            permit = reserved.clone().acquire_owned() => permit.ok(),
        }
    }

    pub(super) async fn background(&self) -> Option<OwnedSemaphorePermit> {
        self.shared.clone().acquire_owned().await.ok()
    }

    pub(super) fn try_background(&self) -> Option<OwnedSemaphorePermit> {
        self.shared.clone().try_acquire_owned().ok()
    }
}
