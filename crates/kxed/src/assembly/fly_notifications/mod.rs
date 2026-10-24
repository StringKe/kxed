//! Fly 通知中心的数据面。Fly 不依赖 notify plugin，只认识 `PanelNotificationSource`；这里用 `ctx.notifications(&uid)` 实现它，
//! 在应用 plugin 之前启动并以 `Arc<dyn PanelNotificationSource>` 放进 AppState。`NotifyStore` 每次调用时现取，所以不要求 `NotifyPlugin` 先启动。

use crate::plugin::{Plugin, PluginResult, PluginRun};
use crate::topic::ChannelRules;
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, ChannelCtx, ChannelParams, CursorQuery, Uid};
use kxed_livecell_fly::sdui::{ComponentFuture, Text, Viewer, WarnWindow};
use kxed_livecell_fly::{
    PanelNotification, PanelNotificationPage, PanelNotificationSource, ResourceError,
    ResourceErrorKind,
};
use kxed_plugin_notify::{AppCtxNotify, DatabaseNotification, NotifyError};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

pub(crate) struct FlyNotificationsPlugin;

impl Plugin for FlyNotificationsPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let app = AppCtx::new(ctx.app_state());
        let source: Arc<dyn PanelNotificationSource> = Arc::new(NotifyInbox { app });
        ctx.provide(source)?;
        if let Some(rules) = ctx.app_state().get::<ChannelRules>() {
            admit_own_inbox(&rules);
        }
        Ok(())
    }
}

/// 收件人与 Livecell 会话通知同一个值：账户所属 guard 加 subject，即 `Identity::uid()` 的文本。
fn notification_topic(guard: &str, subject: &str) -> String {
    format!("private:kxed.notifications.{guard}:{subject}")
}

/// subject 可能含 `.`，所以收件人用 catch-all 段匹配。
const INBOX_PATTERN: &str = "private:kxed.notifications.{*recipient}";

/// 应用登记了 `App::channel` 规则表时，页面订阅的 topic 都按这张表判定，这里补上只放行本人的规则。
/// 不在没有表时建表：表一出现，Livecell 就不再用缺省规则判定应用自己的 `private:` topic。
/// 作为兜底规则插入，应用任一模式（含更宽的 catch-all）匹配到的 topic 仍按应用的规则判定。
fn admit_own_inbox(rules: &ChannelRules) {
    let _ = rules.insert_fallback(
        INBOX_PATTERN,
        |ctx: ChannelCtx, params: ChannelParams| async move {
            let recipient = params.raw("recipient").unwrap_or_default();
            let Some((guard, subject)) = recipient.split_once(':') else {
                return Ok(false);
            };
            let identity = ctx.as_ref().require_identity_of(guard).await?;
            Ok(identity.subject() == subject)
        },
    );
}

/// 在线推送经过时让收件人打开着的 Panel 页面重取未读数，返回本进程排队的页面数；N>1 时 runtime 扇出到其余进程。
/// 没有 Livecell runtime（命令进程）或收件人不是登录用户时什么也不做。
pub(crate) fn refresh(
    state: &AppState,
    uid: &Uid,
    id: &str,
) -> impl Future<Output = usize> + Send + 'static {
    let runtime = state.get::<kxed_plugin_livecell::LivecellRuntime>();
    let topic = uid
        .guard_and_subject()
        .map(|(guard, subject)| notification_topic(guard, subject));
    let id = id.to_owned();
    async move {
        let (Some(runtime), Some(topic)) = (runtime, topic) else {
            return 0;
        };
        let payload = serde_json::json!({ "id": id });
        match runtime.publish(&topic, "kxed.notification", payload).await {
            Ok(queued) => queued,
            Err(error) => {
                tracing::warn!(target: "kxed::livecell", %error, "the Fly notification center could not refresh open pages");
                0
            }
        }
    }
}

struct NotifyInbox {
    app: AppCtx,
}

/// 没有 guard 的 viewer 不是登录用户，读不到任何人的站内信。
fn recipient(viewer: &Viewer) -> Result<Uid, ResourceError> {
    match (viewer.guard(), viewer.subject()) {
        (Some(guard), Some(subject)) => Ok(Uid::of(guard, subject)),
        _ => Err(ResourceError::operation(ResourceErrorKind::Denied)),
    }
}

impl PanelNotificationSource for NotifyInbox {
    fn unread_count<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let to = recipient(viewer)?;
            self.app
                .notifications(&to)
                .unread_count()
                .await
                .map_err(failed)
        })
    }

    fn page<'a>(
        &'a self,
        viewer: &'a Viewer,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<PanelNotificationPage, ResourceError>> {
        Box::pin(async move {
            let to = recipient(viewer)?;
            let query = cursor_query(after, limit)?;
            let page = self
                .app
                .notifications(&to)
                .page(&query)
                .await
                .map_err(failed)?;
            let next = match page.meta {
                kxed_core::PageMeta::Cursor { next_cursor, .. } => next_cursor,
                kxed_core::PageMeta::Offset { .. } => None,
            };
            Ok(PanelNotificationPage {
                notifications: page.data.into_iter().map(shown).collect(),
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
            let to = recipient(viewer)?;
            self.app
                .notifications(&to)
                .mark_read(id)
                .await
                .map_err(failed)
        })
    }

    fn mark_all_read<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let to = recipient(viewer)?;
            self.app
                .notifications(&to)
                .mark_all_read()
                .await
                .map_err(failed)
        })
    }

    fn topic(&self, viewer: &Viewer) -> Option<String> {
        Some(notification_topic(viewer.guard()?, viewer.subject()?))
    }
}

/// 游标只来自上一页的 `next`，是 base64url；其他字符说明调用方传错了，不拼进查询串。
fn cursor_query(after: Option<&str>, limit: usize) -> Result<CursorQuery, ResourceError> {
    let invalid = || ResourceError::operation(ResourceErrorKind::Invalid);
    let mut uri = format!("/?limit={limit}");
    if let Some(after) = after {
        let base64url = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        if after.is_empty() || !after.bytes().all(base64url) {
            return Err(invalid());
        }
        uri.push_str("&after=");
        uri.push_str(after);
    }
    let uri: axum::http::Uri = uri.parse().map_err(|_| invalid())?;
    CursorQuery::from_uri(&uri).map_err(|_| invalid())
}

/// 站内信正文按约定取 `title`、`body` 与 `url` 三个字符串键；`title_key`、`body_key` 是目录 key，优先于同名字面文案，
/// 由 Fly 按读者的页面语言翻译。两者都没有时标题用通知名。
fn shown(notification: DatabaseNotification) -> PanelNotification {
    let text = |key: &str| {
        notification
            .body
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let localized = |key: &str, literal: &str| {
        text(key)
            .map(|key| Text::Message(key.into()))
            .or_else(|| text(literal).map(Text::plain))
    };
    PanelNotification {
        title: localized("title_key", "title")
            .unwrap_or_else(|| Text::plain(notification.name.clone())),
        body: localized("body_key", "body"),
        url: text("url"),
        id: notification.id,
        read_at: notification.read_at.map(SystemTime::from),
        created_at: SystemTime::from(notification.created_at),
    }
}

/// 存储不可用时每次打开页面都会走到这里，按时间窗口合并；页面只显示通用的读取失败，原文可能带连接信息，日志只记错误码。
static UNAVAILABLE: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

fn failed(error: NotifyError) -> ResourceError {
    let error = kxed_core::AppErr::from(error);
    if let Some(suppressed) = UNAVAILABLE.admit() {
        tracing::warn!(target: "kxed::livecell", code = error.code().unwrap_or("-"), suppressed, "the Fly notification center could not read the notify inbox");
    }
    ResourceError::operation(ResourceErrorKind::Failed)
}
