use kxed_livecell_sdui::{Closure, Html, IntoClosure, Language};
use std::sync::Arc;

/// 导航条目的名字与图标。`page`、`dashboard` 与 `resource` 三个入口都落成这一种值：
/// 名字在每次 mount 时按 page 语言求值，`&str` 与 `String` 是不随语言变的固定文案。
#[derive(Clone)]
pub struct Label {
    text: Arc<dyn Fn(&Language) -> String + Send + Sync>,
    pub(super) icon: Option<Closure<Html>>,
}

impl Label {
    /// 按 page 语言取名字。闭包收 `&Language`，与 `DashboardContract::localized_label(page)` 同形，参数不必标注类型。
    pub fn new<S: Into<String>>(text: impl Fn(&Language) -> S + Send + Sync + 'static) -> Self {
        Self {
            text: Arc::new(move |page: &Language| -> String { text(page).into() }),
            icon: None,
        }
    }

    /// 侧栏条目的图标，与 `ResourceContract::icon`、`DashboardContract::icon` 是同一个槽位；
    /// 缺省没有，桌面折叠后显示名字首字。与 SDUI `NavigationItem::icon` 同收 `impl IntoClosure<Html>`，渲染时求值。
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    pub(super) fn text(&self, page: &Language) -> String {
        (self.text)(page)
    }
}

/// `Panel::page` 的名字参数：固定文案 `&str`、`String`、`&String`，或按 page 语言取名字、可带图标的 [`Label`]。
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

impl IntoLabel for &String {
    fn into_label(self) -> Label {
        self.clone().into_label()
    }
}

impl IntoLabel for String {
    fn into_label(self) -> Label {
        Label::new(move |_| self.clone())
    }
}
