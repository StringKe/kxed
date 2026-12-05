use super::credentials::credentials_match;
use super::{PageState, RuntimeError};
use crate::sync::atomic::{AtomicUsize, Ordering};
use crate::Viewer;
use std::ops::Deref;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

/// page 表里的一项。凭据在 mount 后保持不变，放在页锁之外：凭据不对的命令与超出排队上限的命令不必排进一个慢 page 的锁队列就能被拒绝。
pub(super) struct PageCell {
    component_name: &'static str,
    connection: String,
    csrf: String,
    viewer: Viewer,
    session: Arc<str>,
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
            component_name: state.component.component_name(),
            connection: state.connection.clone(),
            csrf: state.csrf.clone(),
            viewer: state.viewer.clone(),
            session: state.session.as_str().into(),
            path: route.0.into(),
            query: route.1.map(Into::into),
            queued: AtomicUsize::new(0),
            session_queued,
            state: Arc::new(AsyncMutex::new(state)),
        }
    }

    pub(super) fn session(&self) -> &str {
        &self.session
    }

    pub(super) fn component_name(&self) -> &'static str {
        self.component_name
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
        reserve(
            &self.queued,
            page_limit,
            &self.session_queued,
            session_limit,
        )
    }
}

/// 先占 page 名额再占 session 名额；第二步失败时第一步的 slot 因 drop 回滚，两个计数都不留下占用。
fn reserve<'a>(
    queued: &'a AtomicUsize,
    page_limit: usize,
    session_queued: &'a AtomicUsize,
    session_limit: usize,
) -> Result<[QueueSlot<'a>; 2], RuntimeError> {
    let page = claim(queued, page_limit, "page command queue")?;
    let session = claim(session_queued, session_limit, "session command queue")?;
    Ok([page, session])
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

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::reserve;
    use crate::sync::atomic::{AtomicUsize, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 两个任务同时预留时只有一方拿到名额，另一方占到的 page 名额随之退回；全部释放后两个计数归零。
    /// 两边都预留过之前不释放：否则先成功的一方放下名额后另一方还能再占，测不到 session 上限。
    #[test]
    fn a_held_slot_fails_the_session_claim_and_rolls_back_the_page_claim() {
        loom::model(|| {
            let queued = Arc::new(AtomicUsize::new(0));
            let session_queued = Arc::new(AtomicUsize::new(0));
            let attempts = Arc::new(AtomicUsize::new(0));
            let claimants: Vec<_> = (0..2)
                .map(|_| {
                    let queued = Arc::clone(&queued);
                    let session_queued = Arc::clone(&session_queued);
                    let attempts = Arc::clone(&attempts);
                    thread::spawn(move || {
                        let reservation = reserve(&queued, 2, &session_queued, 1);
                        attempts.fetch_add(1, Ordering::AcqRel);
                        while attempts.load(Ordering::Acquire) < 2 {
                            thread::yield_now();
                        }
                        let granted = reservation.is_ok();
                        drop(reservation);
                        granted
                    })
                })
                .collect();
            let granted: Vec<bool> = claimants
                .into_iter()
                .map(|claimant| claimant.join().unwrap())
                .collect();
            assert_eq!(
                granted.iter().filter(|granted| **granted).count(),
                1,
                "{granted:?}"
            );
            assert_eq!(queued.load(Ordering::Acquire), 0);
            assert_eq!(session_queued.load(Ordering::Acquire), 0);
        });
    }
}
