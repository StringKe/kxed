use super::credentials::credentials_match;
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
    path: Arc<str>,
    query: Option<Arc<str>>,
    queued: AtomicUsize,
    session_queued: Arc<AtomicUsize>,
    state: Arc<AsyncMutex<PageState>>,
}

impl PageCell {
    pub(super) fn new(
        state: PageState,
        route: (String, Option<String>),
        session_queued: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            connection: state.connection.clone(),
            csrf: state.csrf.clone(),
            viewer: state.viewer.clone(),
            path: route.0.into(),
            query: route.1.map(Into::into),
            queued: AtomicUsize::new(0),
            session_queued,
            state: Arc::new(AsyncMutex::new(state)),
        }
    }

    pub(super) fn shared(&self) -> Arc<AsyncMutex<PageState>> {
        self.state.clone()
    }

    /// mount 时的路径与查询串，命令复查授权时按它裁决。
    pub(super) fn route(&self) -> (&str, Option<&str>) {
        (&self.path, self.query.as_deref())
    }

    pub(super) fn authorize(
        &self,
        connection: &str,
        csrf: &str,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        if !credentials_match(&self.connection, &self.csrf, connection, csrf)
            || &self.viewer != viewer
        {
            return Err(RuntimeError::Unauthorized);
        }
        Ok(())
    }

    /// 占本页与所属 session 各一个排队名额直到返回的 slot 被 drop；名额包含正在持锁执行的那条命令。
    pub(super) fn enqueue(
        &self,
        page_limit: usize,
        session_limit: usize,
    ) -> Result<[QueueSlot<'_>; 2], RuntimeError> {
        let page = claim(&self.queued, page_limit, "page command queue")?;
        let session = claim(&self.session_queued, session_limit, "session command queue")?;
        Ok([page, session])
    }
}

fn claim<'a>(
    queued: &'a AtomicUsize,
    limit: usize,
    resource: &'static str,
) -> Result<QueueSlot<'a>, RuntimeError> {
    let previous = queued.fetch_add(1, Ordering::AcqRel);
    if previous >= limit {
        queued.fetch_sub(1, Ordering::AcqRel);
        return Err(RuntimeError::Busy { resource });
    }
    Ok(QueueSlot(queued))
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
