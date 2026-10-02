use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 控制面闸门：后台读只取 `shared`，前台读取与取消另有 1 个后台读拿不到的 `reserved` 许可。
/// 闸门只有 1 个许可时预留不出，前台与后台共用这 1 个。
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
