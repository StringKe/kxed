use crate::{Html, HtmlButton, HtmlSection, HtmlSpan, Locale, ToHtml};
use std::sync::Arc;

/// 已投递到 session 的一条通知；sdui 的 `Notification` 是构造它的 builder。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: String,
    pub level: String,
    pub message: String,
    pub read: bool,
}

/// 通知列表的自定义渲染回调，产出替换默认样式的 `Html`；第二个参数是通知所在 page 协商出的 locale。
type NotificationRenderFn = Arc<dyn Fn(&[NotificationRecord], &Locale) -> Html + Send + Sync>;

#[derive(Clone)]
pub struct NotificationRenderer(NotificationRenderFn);

impl NotificationRenderer {
    pub fn new<F>(renderer: F) -> Self
    where
        F: Fn(&[NotificationRecord]) -> Html + Send + Sync + 'static,
    {
        Self(Arc::new(move |notifications, _| renderer(notifications)))
    }

    pub fn localized<F>(renderer: F) -> Self
    where
        F: Fn(&[NotificationRecord], &Locale) -> Html + Send + Sync + 'static,
    {
        Self(Arc::new(renderer))
    }

    pub fn render(&self, notifications: &[NotificationRecord], locale: &Locale) -> Html {
        (self.0)(notifications, locale)
    }
}

/// 通知区在 page root 之外、没有 Alpine 作用域，读与关闭都走 runtime 的 `data-livecell-click` 委托；
/// 委托按最近的动作元素命中，点关闭键不会同时标记已读。关闭键的可访问名取 engine 内置目录。
impl Default for NotificationRenderer {
    fn default() -> Self {
        Self::localized(|notifications, locale| {
            let close = crate::i18n::builtin().message(locale, "livecell-notification-close");
            let mut body = HtmlSection::new().class("kxed-notifications");
            for notification in notifications {
                let params = serde_json::json!([{ "id": notification.id }]).to_string();
                let item = HtmlSection::new()
                    .class("kxed-notification")
                    .data("livecell-key", format!("notification:{}", notification.id))
                    .data("notification-id", &notification.id)
                    .data("level", &notification.level)
                    .data("read", notification.read.to_string())
                    .data("livecell-click", "$notifications.read")
                    .data("livecell-params", &params)
                    .child(HtmlSpan::new().child(Html::text(&notification.message)))
                    .child(
                        HtmlButton::new()
                            .r#type("button")
                            .class("kxed-close-button")
                            .data("livecell-click", "$notifications.close")
                            .data("livecell-params", &params)
                            .aria("label", &close)
                            .child(Html::text("×")),
                    );
                body = body.child(item);
            }
            body.to_html()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_notifications_use_delegated_actions_without_alpine_expressions() {
        let html = NotificationRenderer::default()
            .render(
                &[NotificationRecord {
                    id: "a'1\"".to_string(),
                    level: "info".to_string(),
                    message: "Saved".to_string(),
                    read: false,
                }],
                &Locale::en(),
            )
            .into_string();
        assert!(!html.contains("x-on"), "{html}");
        assert!(html.contains("data-livecell-click=\"$notifications.read\""));
        assert!(html.contains("data-livecell-click=\"$notifications.close\""));
        assert!(html.contains("class=\"kxed-close-button\""), "{html}");
        let params = "data-livecell-params=\"[{&quot;id&quot;:&quot;a&#39;1\\&quot;&quot;}]\"";
        assert_eq!(html.matches(params).count(), 2, "{html}");
    }

    #[test]
    fn the_default_close_button_label_follows_the_page_locale() {
        let record = NotificationRecord {
            id: "1".to_string(),
            level: "info".to_string(),
            message: "Saved".to_string(),
            read: false,
        };
        for (tag, label) in [
            ("en", "Close notification"),
            ("zh-CN", "关闭通知"),
            ("ja", "Close notification"),
        ] {
            let locale = Locale::parse(tag).unwrap();
            let html = NotificationRenderer::default()
                .render(std::slice::from_ref(&record), &locale)
                .into_string();
            assert!(
                html.contains(&format!("aria-label=\"{label}\"")),
                "{tag}: {html}"
            );
        }
    }
}
