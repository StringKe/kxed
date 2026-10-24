//! 运维页面经公开的 `ResourceContract` 方法与真实列表页驱动，数据来自进程内的 `QueueAdmin` 替身。

mod dead_letters;
mod logs;
mod queues;
mod requests;

use super::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
use crate::account::Operators;
use crate::{ListPage, ResourceContract, ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::{ComponentFuture, LivecellRuntime, Locale, Viewer};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const GUARD: &str = "web";

/// subject 1 是运维，2 是运维租户里的普通成员，3 的角色读不出来。
pub(super) fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard(GUARD)
        .with_tenant(tenant)
}

pub(super) fn operator() -> Viewer {
    viewer("1", "ops")
}

pub(super) fn operators() -> Operators {
    Operators::new("ops", ["operator"])
}

pub(super) async fn role_of(viewer: Viewer) -> Result<Option<String>, ResourceError> {
    match viewer.subject() {
        Some("1") => Ok(Some("operator".to_owned())),
        Some("2") => Ok(Some("member".to_owned())),
        _ => Err(ResourceError::operation(ResourceErrorKind::Failed)),
    }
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

pub(super) fn letter(id: &str, name: &str) -> DeadLetter {
    DeadLetter {
        id: id.to_owned(),
        name: name.to_owned(),
        failed_at: SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000),
        failure_code: Some("payment_declined".to_owned()),
        failure: Some("card declined".to_owned()),
    }
}

/// 列表页挂在 Resource 的缺省地址上，首屏 HTML 就是浏览器整页打开看到的内容。
pub(super) async fn mount<R: ResourceContract + Clone>(resource: &R, viewer: Viewer) -> String {
    let runtime = LivecellRuntime::default();
    let page = resource.clone();
    let path = R::routes().index_pattern().to_owned();
    runtime
        .page(path.clone(), move || ListPage::make(page.clone()))
        .expect("list route");
    let mounted = runtime
        .mount(&path, None, viewer)
        .await
        .expect("mount list");
    mounted.html.__rendered().to_string()
}

/// 装上 Fly 内置目录后按 zh-CN 挂载列表页，证明空态文案两种语言都有。
pub(super) async fn mount_zh<R: ResourceContract + Clone>(resource: &R, viewer: Viewer) -> String {
    let runtime = LivecellRuntime::default();
    let catalog = crate::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    let page = resource.clone();
    let path = R::routes().index_pattern().to_owned();
    runtime
        .page(path.clone(), move || ListPage::make(page.clone()))
        .expect("list route");
    let zh = Locale::parse("zh-CN").unwrap();
    let mounted = runtime
        .mount_localized(&path, None, viewer, None, zh)
        .await
        .expect("mount list");
    mounted.html.__rendered().to_string()
}
