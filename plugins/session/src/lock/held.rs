use crate::{SessionKey, SessionRecords};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 请求持有的租约，随响应扩展交给 session 层外侧，在 record 保存之后释放。
/// 请求被取消或响应在保存失败时被换掉，扩展随之丢弃，`Drop` 另起任务释放，租约不必等到期。
#[derive(Clone)]
pub(crate) struct HeldLease(Arc<Holder>);

struct Holder {
    leases: SessionRecords,
    key: SessionKey,
    owner: u128,
    released: AtomicBool,
}

impl HeldLease {
    pub(super) fn new(leases: SessionRecords, key: SessionKey, owner: u128) -> Self {
        Self(Arc::new(Holder {
            leases,
            key,
            owner,
            released: AtomicBool::new(false),
        }))
    }

    /// 释放失败已计入 `kxed_session_backend_error_total{operation="release"}`，租约到期后自动失效。
    pub(crate) async fn release(self) {
        let holder = &self.0;
        if !holder.released.swap(true, Ordering::AcqRel) {
            let _ = holder.leases.release_lease(holder.key, holder.owner).await;
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        if *self.released.get_mut() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (leases, key, owner) = (self.leases.clone(), self.key, self.owner);
        runtime.spawn(async move {
            let _ = leases.release_lease(key, owner).await;
        });
    }
}
