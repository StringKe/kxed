use crate::{AssetCollector, HtmlBuffer, Language, RenderSink};

/// 默认渲染器不开 `sdui` feature 也要能用，调不到 `sdui::close_button`：关闭键手写与它相同的结构，叉号与 `sdui::icons::x()` 逐字相同。
const CLOSE_ICON: &str = r#"<svg viewBox="0 0 24 24" width="1em" height="1em" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"#;
use std::sync::Arc;

/// 已投递到 session 的一条通知；sdui 的 `Notification` 是构造它的 builder。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: String,
    pub level: String,
    pub message: String,
    pub read: bool,
}

/// 事件之外按收件人投递的一条通知：`("success", "Saved")` 是纯文案，SDUI 的 `&Notification` 是富通知。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveNotice {
    level: String,
    message: String,
}

impl LiveNotice {
    pub fn new(level: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            level: level.into(),
            message: message.into(),
        }
    }

    pub fn level(&self) -> &str {
        &self.level
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl<L: Into<String>, M: Into<String>> From<(L, M)> for LiveNotice {
    fn from((level, message): (L, M)) -> Self {
        Self::new(level, message)
    }
}

/// 通知列表的自定义渲染回调，直写共享 `RenderSink`；第二个参数是通知所在 page 的 `Language`。
type NotificationRenderFn =
    Arc<dyn Fn(&[NotificationRecord], &Language, &mut RenderSink<'_>) + Send + Sync>;

#[derive(Clone)]
pub struct NotificationRenderer(NotificationRenderFn);

impl NotificationRenderer {
    pub fn new<F>(renderer: F) -> Self
    where
        F: Fn(&[NotificationRecord], &mut RenderSink<'_>) + Send + Sync + 'static,
    {
        Self(Arc::new(move |notifications, _, sink| {
            renderer(notifications, sink)
        }))
    }

    /// 回调另外收到通知所在 page 的 `Language`，取文案时直接传它。
    pub fn new_localized<F>(renderer: F) -> Self
    where
        F: Fn(&[NotificationRecord], &Language, &mut RenderSink<'_>) + Send + Sync + 'static,
    {
        Self(Arc::new(renderer))
    }

    /// 脱离 runtime 直接渲染时传 `Language::default()`（英文）或 `Language::from(locale)`。
    pub fn render_to(
        &self,
        notifications: &[NotificationRecord],
        language: &Language,
        sink: &mut RenderSink<'_>,
    ) {
        (self.0)(notifications, language, sink)
    }

    pub fn render_to_string(
        &self,
        notifications: &[NotificationRecord],
        language: &Language,
    ) -> String {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        self.render_to(notifications, language, &mut sink);
        buf.into_string()
    }
}

/// 通知区在 page root 之外、没有 Alpine 作用域，读与关闭都走 runtime 的 `data-livecell-click` 委托；
/// 委托按最近的动作元素命中，点关闭键不会同时标记已读。关闭键的可访问名按 `i18n::builtin_text` 的顺序取。
impl Default for NotificationRenderer {
    fn default() -> Self {
        Self::new_localized(|notifications, language, sink| {
            let close = crate::i18n::builtin_text(
                language,
                crate::i18n::builtin(),
                crate::i18n::NOTIFICATION_CLOSE_KEY,
                &[],
            );
            let close = close.as_str();
            sink.render(crate::view! {
                <section class="kxed-notifications">
                    @for notification in notifications key=notification.id.as_str() {
                        <section
                            class="kxed-notification"
                            data-livecell-key={format!("notification:{}", notification.id)}
                            data-notification-id={notification.id.as_str()}
                            data-level={notification.level.as_str()}
                            data-read={if notification.read { "true" } else { "false" }}
                            role="group"
                            aria-label={notification.message.as_str()}
                            tabindex="-1"
                            data-livecell-click="$notifications.read"
                            data-livecell-params={serde_json::json!([{ "id": notification.id }]).to_string()}
                        >
                            <span>{notification.message.as_str()}</span>
                            <button
                                type="button"
                                class="kxed-close-button kxed-notification-close"
                                data-kxed-size="md"
                                aria-label={close}
                                data-livecell-click="$notifications.close"
                                data-livecell-params={serde_json::json!([{ "id": notification.id }]).to_string()}
                            >
                                <span class="kxed-close-icon" aria-hidden="true">{crate::PreEscaped(CLOSE_ICON)}</span>
                            </button>
                        </section>
                    }
                </section>
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    fn record() -> NotificationRecord {
        NotificationRecord {
            id: "1".to_string(),
            level: "info".to_string(),
            message: "Saved".to_string(),
            read: false,
        }
    }

    fn render(tag: &str, catalog: Option<Arc<Catalog>>) -> String {
        let language = Language::new(Locale::parse(tag).unwrap(), catalog);
        NotificationRenderer::default().render_to_string(&[record()], &language)
    }

    #[test]
    fn default_notifications_use_delegated_actions_without_alpine_expressions() {
        let record = NotificationRecord {
            id: "a'1\"".to_string(),
            ..record()
        };
        let html =
            NotificationRenderer::default().render_to_string(&[record], &Language::default());
        assert!(!html.contains("x-on"), "{html}");
        assert!(html.contains("data-livecell-click=\"$notifications.read\""));
        assert!(html.contains("data-livecell-click=\"$notifications.close\""));
        assert!(
            html.contains("class=\"kxed-close-button kxed-notification-close\""),
            "{html}"
        );
        assert!(html.contains("data-kxed-size=\"md\""), "{html}");
        assert!(
            html.contains("<span class=\"kxed-close-icon\" aria-hidden=\"true\">"),
            "{html}"
        );
        assert!(html.contains(CLOSE_ICON), "{html}");
        let params = "data-livecell-params=\"[{&quot;id&quot;:&quot;a&#39;1\\&quot;&quot;}]\"";
        assert_eq!(html.matches(params).count(), 2, "{html}");
    }

    #[cfg(feature = "sdui")]
    #[test]
    fn the_hand_written_close_icon_matches_the_sdui_icon() {
        assert_eq!(CLOSE_ICON, crate::sdui::icons::x().0);
    }

    #[test]
    fn the_default_close_button_label_follows_the_page_locale() {
        for (tag, label) in [
            ("en", "Close notification"),
            ("zh-CN", "关闭通知"),
            ("ja", "Close notification"),
        ] {
            let html = render(tag, None);
            assert!(
                html.contains(&format!("aria-label=\"{label}\"")),
                "{tag}: {html}"
            );
        }
    }

    /// 关闭键与 runtime 提示同一查找顺序：应用目录里 page locale 的条目优先，没写的语言仍取内置文案。
    #[test]
    fn the_application_catalog_supplies_the_close_button_label() {
        let catalog = Arc::new(
            Catalog::builder()
                .add_ftl("ja", "livecell-notification-close = 通知を閉じる")
                .unwrap()
                .add_ftl("en", "livecell-notification-close = Dismiss")
                .unwrap()
                .build(),
        );
        for (tag, label) in [
            ("ja", "通知を閉じる"),
            ("en", "Dismiss"),
            ("zh-CN", "关闭通知"),
        ] {
            let html = render(tag, Some(catalog.clone()));
            assert!(
                html.contains(&format!("aria-label=\"{label}\"")),
                "{tag}: {html}"
            );
        }
    }
}
