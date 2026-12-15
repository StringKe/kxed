//! 运维页面的槽位与动作判定，数据来自进程内的 `QueueAdmin` 替身。

mod audit_log;
mod dead_letters;
mod queues;
mod requests;

use super::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
use crate::fly::{ResourceError, ResourceErrorKind};
pub(crate) use crate::sdui::csp_subset::assert_csp_subset;
use crate::sdui::{ComponentFuture, Viewer};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use std::sync::{Arc, Mutex};

const GUARD: &str = "web";

struct TestOpsAuthorizer;

impl Authorizer for TestOpsAuthorizer {
    fn inspect<'a>(
        &'a self,
        req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if req.principal.id() == "3" {
                return Err(AuthzError::Unavailable("auth store down".to_owned()));
            }
            let allowed = req.principal.id() == "1" && req.context.tenant.as_deref() == Some("ops");
            if allowed {
                Ok(AuthzDecision::allow(vec!["ops-allow".to_owned()], 1))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

/// subject 1 是运维，2 是运维租户里的普通成员，3 触发授权引擎不可用错误。
pub(super) fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard(GUARD)
        .with_tenant(tenant)
        .with_authorizer(Arc::new(TestOpsAuthorizer))
}

pub(super) fn operator() -> Viewer {
    viewer("1", "ops")
}

#[derive(Default)]
pub(super) struct Store {
    pub(super) queues: Vec<QueueStatus>,
    pub(super) letters: Vec<DeadLetter>,
    pub(super) failing: bool,
    /// 重放到这个 id 时失败，模拟批量重放中途存储不可用。
    pub(super) fail_replay_at: Option<String>,
    pub(super) replayed: Vec<String>,
}

#[derive(Clone, Default)]
pub(super) struct FakeAdmin(pub(super) Arc<Mutex<Store>>);

impl FakeAdmin {
    pub(super) fn with(store: Store) -> Self {
        Self(Arc::new(Mutex::new(store)))
    }

    pub(super) fn shared(&self) -> Arc<dyn QueueAdmin> {
        Arc::new(self.clone())
    }

    fn store(&self) -> Result<std::sync::MutexGuard<'_, Store>, ResourceError> {
        let store = self.0.lock().unwrap();
        match store.failing {
            true => Err(ResourceError::operation(ResourceErrorKind::Failed)),
            false => Ok(store),
        }
    }
}

fn not_found() -> ResourceError {
    ResourceError::operation(ResourceErrorKind::NotFound)
}

impl QueueAdmin for FakeAdmin {
    fn queues(&self) -> ComponentFuture<'_, Result<Vec<QueueStatus>, ResourceError>> {
        Box::pin(async move { Ok(self.store()?.queues.clone()) })
    }

    fn pause<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.set_paused(queue, true) })
    }

    fn resume<'a>(&'a self, queue: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.set_paused(queue, false) })
    }

    fn dead_letters<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<DeadLetterPage, ResourceError>> {
        Box::pin(async move {
            let store = self.store()?;
            let start = match after {
                Some(after) => store
                    .letters
                    .iter()
                    .position(|row| row.id == after)
                    .map(|at| at + 1),
                None => Some(0),
            };
            let rest = &store.letters
                [start.ok_or_else(|| ResourceError::operation(ResourceErrorKind::Invalid))?..];
            let letters: Vec<DeadLetter> = rest.iter().take(limit).cloned().collect();
            let next = (rest.len() > limit)
                .then(|| letters.last().map(|row| row.id.clone()))
                .flatten();
            Ok(DeadLetterPage { letters, next })
        })
    }

    fn replay<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            let mut store = self.store()?;
            if store.fail_replay_at.as_deref() == Some(id) {
                return Err(ResourceError::operation(ResourceErrorKind::Failed));
            }
            let at = store
                .letters
                .iter()
                .position(|row| row.id == id)
                .ok_or_else(not_found)?;
            store.letters.remove(at);
            store.replayed.push(id.to_owned());
            Ok(format!("{id}-new"))
        })
    }

    fn purge<'a>(&'a self, ids: &'a [String]) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let mut store = self.store()?;
            let before = store.letters.len();
            store.letters.retain(|row| !ids.contains(&row.id));
            Ok((before - store.letters.len()) as u64)
        })
    }
}

impl FakeAdmin {
    fn set_paused(&self, queue: &str, paused: bool) -> Result<(), ResourceError> {
        let mut store = self.store()?;
        let found = store.queues.iter_mut().find(|row| row.name == queue);
        found.ok_or_else(not_found)?.paused = paused;
        Ok(())
    }
}
