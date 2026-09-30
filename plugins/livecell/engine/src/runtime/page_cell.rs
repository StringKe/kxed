use super::{PageState, RuntimeError};
use crate::Viewer;
use std::ops::Deref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

/// page 表里的一项。凭据在 mount 后不再变化，放在页锁之外：凭据不对的命令与
/// 超出排队上限的命令不必排进一个慢 page 的锁队列就能被拒绝。
pub(super) struct PageCell {
    connection: String,
    csrf: String,
    viewer: Viewer,
    queued: AtomicUsize,
    state: Arc<AsyncMutex<PageState>>,
}

impl PageCell {
    pub(super) fn new(state: PageState) -> Self {
        Self {
            connection: state.connection.clone(),
            csrf: state.csrf.clone(),
            viewer: state.viewer.clone(),
            queued: AtomicUsize::new(0),
            state: Arc::new(AsyncMutex::new(state)),
        }
    }

    pub(super) fn shared(&self) -> Arc<AsyncMutex<PageState>> {
        self.state.clone()
    }

    pub(super) fn authorize(
        &self,
        connection: &str,
        csrf: &str,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        if self.connection != connection || self.csrf != csrf || &self.viewer != viewer {
            return Err(RuntimeError::Unauthorized);
        }
        Ok(())
    }

    /// 占一个排队名额直到返回的 slot 被 drop；名额包含正在持锁执行的那条命令。
    pub(super) fn enqueue(&self, limit: usize) -> Result<QueueSlot<'_>, RuntimeError> {
        let previous = self.queued.fetch_add(1, Ordering::AcqRel);
        if previous >= limit {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            return Err(RuntimeError::Busy {
                resource: "page command queue",
            });
        }
        Ok(QueueSlot(&self.queued))
    }
}

impl Deref for PageCell {
    type Target = AsyncMutex<PageState>;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

pub(super) struct QueueSlot<'a>(&'a AtomicUsize);

impl Drop for QueueSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
