use crate::{Html, HtmlButton, HtmlSection, HtmlSpan, ToHtml};
use std::sync::Arc;

/// 已投递到 session 的一条通知；sdui 的 `Notification` 是构造它的 builder。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: String,
    pub level: String,
    pub message: String,
    pub read: bool,
}

/// 通知列表的自定义渲染回调，产出替换默认样式的 `Html`。
type NotificationRenderFn = Arc<dyn Fn(&[NotificationRecord]) -> Html + Send + Sync>;

#[derive(Clone)]
pub struct NotificationRenderer(NotificationRenderFn);

impl NotificationRenderer {
    pub fn new<F>(renderer: F) -> Self
    where
        F: Fn(&[NotificationRecord]) -> Html + Send + Sync + 'static,
    {
        Self(Arc::new(renderer))
    }

    pub fn render(&self, notifications: &[NotificationRecord]) -> Html {
        (self.0)(notifications)
    }
}

impl Default for NotificationRenderer {
    fn default() -> Self {
        Self::new(|notifications| {
            let mut body = HtmlSection::new().class("kxed-notifications");
            for notification in notifications {
                let read = format!(
                    "$kxed.send('$notifications.read', {{id: '{}'}})",
                    notification.id
                );
                let close = format!(
                    "$kxed.send('$notifications.close', {{id: '{}'}})",
                    notification.id
                );
                let item = HtmlSection::new()
                    .class("kxed-notification")
                    .data("livecell-key", format!("notification:{}", notification.id))
                    .data("notification-id", &notification.id)
                    .data("level", &notification.level)
                    .data("read", notification.read.to_string())
                    .attr("x-on:click", read)
                    .child(HtmlSpan::new().child(Html::text(&notification.message)))
                    .child(
                        HtmlButton::new()
                            .r#type("button")
                            .attr("x-on:click.stop", close)
                            .aria("label", "Close notification")
                            .child(Html::text("×")),
                    );
                body = body.child(item);
            }
            body.to_html()
        })
    }
}
