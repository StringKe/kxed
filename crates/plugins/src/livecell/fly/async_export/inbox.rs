use super::{AsyncExportJob, AsyncExportNotifier};
use kxed_livecell::fly::{
    PanelNotification, PanelNotificationPage, PanelNotificationSource, ResourceError,
};
use kxed_livecell::sdui::{ComponentFuture, Viewer};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

type InboxKey = (String, Option<String>);

/// 线程安全的导出站内信收件箱：同时实现 [`PanelNotificationSource`] 与 [`AsyncExportNotifier`]，按 `(actor_id, tenant)` 隔离运维人员通知。
#[derive(Clone, Default)]
pub struct FlyExportInbox {
    entries: Arc<Mutex<BTreeMap<InboxKey, Vec<PanelNotification>>>>,
}

impl FlyExportInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &self,
        actor_id: impl Into<String>,
        tenant: Option<String>,
        notification: PanelNotification,
    ) {
        let key = (actor_id.into(), tenant);
        let mut guard = self.entries.lock().expect("fly export inbox lock poisoned");
        let list = guard.entry(key).or_default();
        list.insert(0, notification);
    }

    fn key_for(viewer: &Viewer) -> InboxKey {
        let subject = viewer.subject().unwrap_or_default().to_owned();
        let tenant = viewer.tenant().map(str::to_owned);
        (subject, tenant)
    }
}

impl AsyncExportNotifier for FlyExportInbox {
    fn notify<'a>(
        &'a self,
        job: &'a AsyncExportJob,
        notification: PanelNotification,
    ) -> ComponentFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.push(job.actor_id.clone(), job.tenant.clone(), notification);
            Ok(())
        })
    }
}

impl PanelNotificationSource for FlyExportInbox {
    fn unread_count<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let key = Self::key_for(viewer);
            let guard = self.entries.lock().expect("fly export inbox lock poisoned");
            let count = guard
                .get(&key)
                .map(|items| items.iter().filter(|item| item.read_at.is_none()).count() as u64)
                .unwrap_or(0);
            Ok(count)
        })
    }

    fn page<'a>(
        &'a self,
        viewer: &'a Viewer,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<PanelNotificationPage, ResourceError>> {
        Box::pin(async move {
            let key = Self::key_for(viewer);
            let limit = limit.clamp(1, 100);
            let guard = self.entries.lock().expect("fly export inbox lock poisoned");
            let Some(items) = guard.get(&key) else {
                return Ok(PanelNotificationPage::default());
            };
            let start = match after {
                Some(cursor) => items
                    .iter()
                    .position(|item| item.id == cursor)
                    .map(|idx| idx + 1)
                    .unwrap_or(items.len()),
                None => 0,
            };
            let slice: Vec<PanelNotification> =
                items.iter().skip(start).take(limit).cloned().collect();
            let has_more = start + slice.len() < items.len();
            let next = if has_more {
                slice.last().map(|item| item.id.clone())
            } else {
                None
            };
            Ok(PanelNotificationPage {
                notifications: slice,
                next,
            })
        })
    }

    fn mark_read<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a str,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>> {
        Box::pin(async move {
            let key = Self::key_for(viewer);
            let mut guard = self.entries.lock().expect("fly export inbox lock poisoned");
            let Some(items) = guard.get_mut(&key) else {
                return Ok(false);
            };
            let Some(item) = items.iter_mut().find(|item| item.id == id) else {
                return Ok(false);
            };
            if item.read_at.is_some() {
                return Ok(false);
            }
            item.read_at = Some(SystemTime::now());
            Ok(true)
        })
    }

    fn mark_all_read<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let key = Self::key_for(viewer);
            let mut guard = self.entries.lock().expect("fly export inbox lock poisoned");
            let Some(items) = guard.get_mut(&key) else {
                return Ok(0);
            };
            let now = SystemTime::now();
            let mut updated = 0_u64;
            for item in items.iter_mut() {
                if item.read_at.is_none() {
                    item.read_at = Some(now);
                    updated += 1;
                }
            }
            Ok(updated)
        })
    }
}
