use kxed_livecell_sdui::{Html, MountCtx};
use std::sync::Arc;

/// 导航条目的名字与图标。`page`、`dashboard` 与 `resource` 三个入口都落成这一种值：
/// 名字在每次 mount 时按 page 语言求值，`&str` 与 `String` 是不随语言变的固定文案。
#[derive(Clone)]
pub struct Label {
    text: Arc<dyn Fn(&MountCtx<'_>) -> String + Send + Sync>,
    icon: Option<Html>,
}

impl Label {
    pub fn new(label: impl IntoLabel) -> Self {
        label.into_label()
    }

    /// 侧栏条目的图标，与 `ResourceContract::navigation_icon` 同义；缺省没有，桌面折叠后显示名字首字。
    pub fn navigation_icon(mut self, icon: Html) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(super) fn localized(
        text: impl Fn(&MountCtx<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        Self {
            text: Arc::new(text),
            icon: None,
        }
    }

    pub(super) fn text(&self, ctx: &MountCtx<'_>) -> String {
        (self.text)(ctx)
    }

    pub(super) fn icon(&self) -> Option<&Html> {
        self.icon.as_ref()
    }

    pub(super) fn with_icon(mut self, icon: Option<Html>) -> Self {
        self.icon = icon;
        self
    }
}

/// `Panel::page` 的名字参数：固定文案、按 page 语言取文案的闭包 `|ctx: &MountCtx| ..`，或带图标的 [`Label`]。
pub trait IntoLabel {
    fn into_label(self) -> Label;
}

impl IntoLabel for Label {
    fn into_label(self) -> Label {
        self
    }
}

impl IntoLabel for &str {
    fn into_label(self) -> Label {
        self.to_owned().into_label()
    }
}

impl IntoLabel for String {
    fn into_label(self) -> Label {
        Label::localized(move |_| self.clone())
    }
}

impl<F, S> IntoLabel for F
where
    F: Fn(&MountCtx<'_>) -> S + Send + Sync + 'static,
    S: Into<String>,
{
    fn into_label(self) -> Label {
        Label::localized(move |ctx| self(ctx).into())
    }
}
