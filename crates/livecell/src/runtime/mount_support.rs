//! mount 期辅助类型与容量/超时记录。

use super::{MountError, PageCell, RuntimeInner};
use crate::MountReason;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::Instant;

/// mount 的来由与截止时刻。命令内的导航 mount 沿用所在命令的截止时刻，mount 自己的超时因此先于命令期限判定，组件经释放队列拿到 `drop_component`。
#[derive(Clone)]
pub(super) struct MountTurn {
    pub(super) reason: MountReason,
    pub(super) deadline: Instant,
    pub(super) locale: crate::Locale,
    pub(super) supports_region_patch: bool,
    #[cfg(feature = "fly")]
    pub(super) recovery: Option<super::recovery::Origin>,
}

impl MountTurn {
    pub(super) fn fresh(
        reason: MountReason,
        limit: std::time::Duration,
        locale: crate::Locale,
    ) -> Self {
        Self {
            reason,
            deadline: Instant::now() + limit,
            locale,
            supports_region_patch: false,
            #[cfg(feature = "fly")]
            recovery: None,
        }
    }

    pub(super) fn with_region_patch(mut self, supported: bool) -> Self {
        self.supports_region_patch = supported;
        self
    }

    #[cfg(feature = "fly")]
    pub(super) fn with_recovery(mut self, origin: super::recovery::Origin) -> Self {
        self.recovery = Some(origin);
        self
    }
}

/// 在途 mount 占用的名额，登记完成或 mount 失败时归还。
pub(super) struct MountSlot<'a>(Option<&'a AtomicUsize>);

impl Drop for MountSlot<'_> {
    fn drop(&mut self) {
        if let Some(mounting) = self.0 {
            mounting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl RuntimeInner {
    /// 检查与预留在同一把 `pages` 锁下完成；替换本进程仍在册 page 的重挂不改变名额，不占预留。
    pub(super) fn reserve_mount(&self, replacing_page: Option<&str>) -> Option<MountSlot<'_>> {
        let pages = self.pages.write().unwrap_or_else(|e| e.into_inner());
        if replacing_page.is_some_and(|old| pages.contains_key(old)) {
            return Some(MountSlot(None));
        }
        if pages.len() + self.mounting.load(Ordering::Acquire) >= self.config.max_pages {
            return None;
        }
        self.mounting.fetch_add(1, Ordering::AcqRel);
        Some(MountSlot(Some(&self.mounting)))
    }

    pub(super) fn record_mount_timeout(&self, path: &str) {
        self.counters.mount_timeouts.fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = self.counters.timeout_warnings.admit() {
            tracing::warn!(
                target: "kxed::livecell",
                path,
                timeout_ms = self.config.command_timeout.as_millis() as u64,
                suppressed,
                "livecell component mount exceeded its deadline"
            );
        }
    }

    pub(super) fn reject_capacity(&self) -> MountError {
        self.mount_capacity_reject_total
            .fetch_add(1, Ordering::Relaxed);
        if let Some(suppressed) = self.capacity_warnings.admit() {
            tracing::warn!(
                target: "kxed::livecell",
                max_pages = self.config.max_pages,
                suppressed,
                "livecell page capacity exhausted, mount rejected"
            );
        }
        MountError::Capacity
    }

    pub(crate) async fn page_last_html(&self, page_id: &str) -> Option<String> {
        let cell = {
            let pages = self.pages.read().unwrap_or_else(|e| e.into_inner());
            pages.get(page_id).cloned()
        }?;
        let state = cell.lock().await;
        state.last_html.clone()
    }
}

impl super::LivecellRuntime {
    pub(crate) async fn page_last_html(&self, page_id: &str) -> Option<String> {
        self.inner.page_last_html(page_id).await
    }

    /// 供外部测试辅助读取页面最近一次整页渲染的 HTML（用于断言局部精细补丁后的最终画面）。
    #[cfg(feature = "testing")]
    pub async fn test_page_last_html(&self, page_id: &str) -> Option<String> {
        self.page_last_html(page_id).await
    }
}

/// 重挂替换本进程仍在册的 page 时名额不变，不算满载。
pub(super) fn at_capacity(
    pages: &HashMap<String, Arc<PageCell>>,
    max_pages: usize,
    replacing_page: Option<&str>,
) -> bool {
    pages.len() >= max_pages && !replacing_page.is_some_and(|old| pages.contains_key(old))
}

pub(super) fn mount_panic(path: &str, stage: &'static str) -> crate::LiveError {
    tracing::error!(target: "kxed::livecell", path, stage, "livecell component panicked during mount");
    crate::LiveError::internal(format!("component panicked during {stage}"))
}
