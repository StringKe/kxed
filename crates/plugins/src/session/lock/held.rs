use crate::session::{SessionKey, SessionRecords};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 请求持有的会话租约，随响应扩展传递至会话层外侧并在记录落库后释放；若请求中途取消或响应被替换，由 `Drop` 异步释放租约。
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
