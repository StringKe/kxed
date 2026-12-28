//! 一张 Panel 页面上的通知中心状态：未读数、Drawer 开合与已取回的列表。取数都在 mount、事件与 topic 消息里完成，render 只读这里。

use super::{PanelNotification, PanelNotificationSource};
use crate::sdui::{
    ComponentEvent, ComponentOperation, DrawerToggle, EventCtx, MountCtx, MountReason,
    TopicMessage, Viewer, WarnWindow,
};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};
use tokio::time::timeout;

/// Drawer 的 key，开合在 field store 的 `$drawer.fly-notifications`。
pub(super) const DRAWER: &str = "fly-notifications";
pub(super) const ACTION_READ: &str = "$fly-notifications.read";
pub(super) const ACTION_READ_ALL: &str = "$fly-notifications.read-all";
pub(super) const ACTION_MORE: &str = "$fly-notifications.more";
pub(super) const ACTION_RETRY: &str = "$fly-notifications.retry";

/// 每次取一页的条数，Drawer 一屏放得下，「加载更多」再取下一页。
const PAGE_SIZE: usize = 20;
/// 单会话通知中心在内存里保留的通知条数上限，防止无限点击「加载更多」撑大单页状态。
pub(crate) const MAX_LOADED_NOTIFICATIONS: usize = 200;

/// 通知存储故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

pub(super) enum List {
    /// 还没有打开过 Drawer，或正在取第一页。
    Idle,
    Ready {
        items: Vec<PanelNotification>,
        next: Option<String>,
    },
    Failed,
}

pub(in crate::fly::panel) struct Inbox {
    source: Arc<dyn PanelNotificationSource>,
    topic: Option<String>,
    /// 读不到时为 `None`：铃铛不带数字，不把故障显示成 0。
    pub(super) unread: Option<u64>,
    pub(super) list: List,
    open: bool,
    limit: Duration,
}

impl Inbox {
    /// 只给登录的 viewer。`limit` 是每次取数的期限。重挂时 Drawer 可能保持打开，所以同时取回第一页。
    pub(in crate::fly::panel) async fn mount(
        source: Arc<dyn PanelNotificationSource>,
        ctx: &mut MountCtx<'_>,
        limit: Duration,
    ) -> Option<Self> {
        let viewer = ctx.viewer().clone();
        if !viewer.is_authenticated() {
            return None;
        }
        let topic = source.topic(&viewer);
        if let Some(topic) = &topic {
            ctx.subscribe(topic.clone());
        }
        let mut inbox = Self {
            source,
            topic,
            unread: None,
            list: List::Idle,
            open: false,
            limit,
        };
        inbox.count(&viewer).await;
        if ctx.reason() == MountReason::Remount {
            inbox.reload(&viewer).await;
        }
        Some(inbox)
    }

    /// 返回 `false` 时事件不属于通知中心，调用方原样交给内层页面。
    pub(in crate::fly::panel) async fn event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        let viewer = ctx.viewer().clone();
        if let Some(toggle) = DrawerToggle::from_event(event) {
            if !toggle.is(DRAWER) {
                return false;
            }
            self.open = toggle.open;
            if toggle.open {
                self.reload(&viewer).await;
                self.count(&viewer).await;
            }
            return true;
        }
        match event.target.as_str() {
            ACTION_READ => {
                let Some(id) = first_param(event) else {
                    return true;
                };
                let source = self.source.clone();
                match self.bounded(source.mark_read(&viewer, &id)).await {
                    Some(_) => {
                        self.mark_local(Some(&id));
                        self.count(&viewer).await;
                    }
                    None => failed(ctx),
                }
            }
            ACTION_READ_ALL => {
                let source = self.source.clone();
                match self.bounded(source.mark_all_read(&viewer)).await {
                    Some(_) => {
                        self.mark_local(None);
                        self.count(&viewer).await;
                    }
                    None => failed(ctx),
                }
            }
            ACTION_MORE => self.more(&viewer, ctx).await,
            ACTION_RETRY => self.reload(&viewer).await,
            _ => return false,
        }
        true
    }

    pub(in crate::fly::panel) fn is_topic(&self, topic: &str) -> bool {
        self.topic.as_deref() == Some(topic)
    }

    /// 返回 `false` 时消息不是本页订阅的通知 topic。
    pub(in crate::fly::panel) async fn info(
        &mut self,
        message: &TopicMessage,
        ctx: &EventCtx<'_>,
    ) -> bool {
        if self.topic.as_deref() != Some(message.topic.as_str()) {
            return false;
        }
        if let Some(open) = drawer_open_from_store(ctx.field_store()) {
            self.open = open;
        }
        let viewer = ctx.viewer();
        self.count(viewer).await;
        if self.open {
            self.reload(viewer).await;
        }
        true
    }

    async fn count(&mut self, viewer: &Viewer) {
        let source = self.source.clone();
        self.unread = self.bounded(source.unread_count(viewer)).await;
    }

    async fn reload(&mut self, viewer: &Viewer) {
        let source = self.source.clone();
        self.list = match self.bounded(source.page(viewer, None, PAGE_SIZE)).await {
            Some(mut page) => {
                page.notifications.truncate(MAX_LOADED_NOTIFICATIONS);
                let next = (page.notifications.len() < MAX_LOADED_NOTIFICATIONS)
                    .then_some(page.next)
                    .flatten();
                List::Ready {
                    items: page.notifications,
                    next,
                }
            }
            None => List::Failed,
        };
    }

    async fn more(&mut self, viewer: &Viewer, ctx: &mut EventCtx<'_>) {
        let List::Ready {
            items,
            next: Some(after),
        } = &self.list
        else {
            return;
        };
        let remaining = MAX_LOADED_NOTIFICATIONS.saturating_sub(items.len());
        if remaining == 0 {
            if let List::Ready { next, .. } = &mut self.list {
                *next = None;
            }
            return;
        }
        let (source, after) = (self.source.clone(), after.clone());
        let Some(page) = self
            .bounded(source.page(viewer, Some(&after), PAGE_SIZE.min(remaining)))
            .await
        else {
            failed(ctx);
            return;
        };
        if let List::Ready { items, next } = &mut self.list {
            let room = MAX_LOADED_NOTIFICATIONS.saturating_sub(items.len());
            items.extend(page.notifications.into_iter().take(room));
            *next = (items.len() < MAX_LOADED_NOTIFICATIONS)
                .then_some(page.next)
                .flatten();
        }
    }

    /// `None` 标记全部；只改已取回的条目，未读数另行重取。
    fn mark_local(&mut self, id: Option<&str>) {
        let List::Ready { items, .. } = &mut self.list else {
            return;
        };
        let now = SystemTime::now();
        for item in items.iter_mut() {
            if item.read_at.is_none() && id.is_none_or(|id| id == item.id) {
                item.read_at = Some(now);
            }
        }
    }

    /// 失败与超时都按读不到处理并记一条合并后的 warn；原文可能带连接信息，不进页面。
    async fn bounded<T, E: std::fmt::Display>(
        &self,
        call: impl Future<Output = Result<T, E>>,
    ) -> Option<T> {
        let error = match timeout(self.limit, call).await {
            Ok(Ok(value)) => return Some(value),
            Ok(Err(error)) => error.to_string(),
            Err(_) => "timed out".to_owned(),
        };
        if let Some(suppressed) = FAILURES.admit() {
            tracing::warn!(target: "kxed::livecell", %error, suppressed, "Fly panel notifications unavailable");
        }
        None
    }
}

fn drawer_open_from_store(field_store: &serde_json::Value) -> Option<bool> {
    let value = field_store
        .get(crate::sdui::DRAWER_FIELD_ROOT)
        .and_then(|drawers| drawers.get(DRAWER));
    crate::sdui::value::boolean_state(value)
}

fn first_param(event: &ComponentEvent) -> Option<String> {
    let ComponentOperation::Call { params, .. } = &event.operation else {
        return None;
    };
    params.first()?.as_str().map(str::to_owned)
}

fn failed(ctx: &mut EventCtx<'_>) {
    let message = crate::fly::i18n::text(ctx, "fly-notifications-update-failed", &[]);
    ctx.notify("danger", message);
}
