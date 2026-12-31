//! 按语种定制单个页签：可见性、角标与完成标记，并由语种条目生成 `Tab`。

use super::{LocalizedLocale, LocalizedTabs};
use crate::sdui::icons::IntoIcon;
use crate::sdui::layouts::tabs::{Tab, TabMark};
use crate::sdui::schema::{Closure, ClosureCtx, Color};
use std::sync::Arc;

type PerLocale<T> = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> T + Send + Sync>;

#[derive(Default)]
pub(super) struct TabCallbacks {
    pub(super) visible: Option<PerLocale<bool>>,
    badge: Option<PerLocale<Option<String>>>,
    badge_color: Option<PerLocale<Color>>,
    mark: Option<PerLocale<Option<TabMark>>>,
}

/// 把按语种的回调固定到一个语种上。
pub(super) fn for_locale<T: 'static>(callback: &PerLocale<T>, code: &str) -> Closure<T> {
    let (callback, code) = (Arc::clone(callback), code.to_owned());
    Closure::new(move |ctx| callback(&code, ctx))
}

impl LocalizedTabs {
    /// 按 locale 动态控制单个页签的可见性。
    pub fn tab_visible<F>(mut self, visible: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    {
        self.per_tab.visible = Some(Arc::new(visible));
        self
    }

    /// 按 locale 动态生成页签角标文字；返回 `None` 或空串时不渲染。
    pub fn tab_badge<F>(mut self, badge: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> Option<String> + Send + Sync + 'static,
    {
        self.per_tab.badge = Some(Arc::new(badge));
        self
    }

    /// 按 locale 动态决定页签角标语义色，优先于 [`Self::badge_color`]。
    pub fn tab_badge_color<F>(mut self, color: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> Color + Send + Sync + 'static,
    {
        self.per_tab.badge_color = Some(Arc::new(color));
        self
    }

    /// 按 locale 在页签文字后面画一个成功色图标，例如这个语种已填完整；返回图标与读屏文字，`None` 不画。
    /// 每次渲染按当时的表单状态求值，要随输入更新时给用到的字段加 `.live()`。
    pub fn tab_mark<F, I, T>(mut self, mark: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> Option<(I, T)> + Send + Sync + 'static,
        I: IntoIcon,
        T: Into<String>,
    {
        self.per_tab.mark = Some(Arc::new(move |code, ctx| {
            mark(code, ctx).map(|(icon, text)| (icon.into_icon(), text.into()))
        }));
        self
    }

    pub(super) fn locale_tab(&self, locale: &LocalizedLocale) -> Tab {
        let (builder, code) = (Arc::clone(&self.builder), locale.code.clone());
        let mut tab = Tab::make(locale.label.clone())
            .slug(locale.code.clone())
            .schema(move |c: &ClosureCtx<'_>| builder(&code, c));
        if let Some(group) = &locale.group {
            tab = tab.group(group);
        }
        if let Ok(parsed) = kxed_i18n::Locale::parse(&locale.code) {
            tab = tab.locale(parsed);
        }
        let per_tab = &self.per_tab;
        if let Some(visible) = &per_tab.visible {
            tab = tab.visible(for_locale(visible, &locale.code));
        }
        if let Some(badge) = &per_tab.badge {
            let badge = for_locale(badge, &locale.code);
            tab = tab.badge(Closure::new(move |c| badge.get(c).unwrap_or_default()));
        }
        if let Some(color) = &per_tab.badge_color {
            tab = tab.badge_color(for_locale(color, &locale.code));
        } else if let Some(color) = &self.badge_color {
            tab = tab.badge_color(color.clone());
        }
        if let Some(mark) = &per_tab.mark {
            tab = tab.mark(for_locale(mark, &locale.code));
        }
        tab
    }
}
