//! 单个页签的声明与 builder：标题、URL slug、角标、图标、分组、可见性与禁用态。

use crate::sdui::PreEscaped;
use crate::sdui::icons::IntoIcon;
use crate::sdui::layouts::builders::layout_visibility_builders;
use crate::sdui::layouts::span::token;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, IntoClosure, IntoSchema, Schema, SchemaSource,
};

pub struct Tab {
    pub(super) label: Closure<String>,
    pub(super) slug: Option<Closure<String>>,
    pub(super) schema: SchemaSource,
    pub(super) badge: Option<Closure<String>>,
    pub(super) badge_color: Option<Closure<Color>>,
    pub(super) icon: Option<PreEscaped<String>>,
    pub(super) visible: Closure<bool>,
    pub(super) disabled: Closure<bool>,
    pub(super) closable: Closure<bool>,
    pub(super) group: Option<Closure<String>>,
    pub(super) locale: Option<crate::Locale>,
    pub(super) mark: Option<Closure<Option<TabMark>>>,
}

/// 页签文字后面的成功色图标与它的读屏文字。
pub(crate) type TabMark = (PreEscaped<String>, String);

impl Tab {
    /// 只给语言页签用，见 [`crate::sdui::LocalizedTabs::tab_mark`]。
    pub(crate) fn mark(mut self, mark: Closure<Option<TabMark>>) -> Self {
        self.mark = Some(mark);
        self
    }

    /// 面板内容的语言，只给语言页签用，决定文本输入框与富文本编辑区的语言和书写方向，面板布局不受影响；代码不是合法 BCP 47（如 `zh.CN`）时不调用，继承页面的。
    pub(crate) fn locale(mut self, locale: crate::Locale) -> Self {
        self.locale = Some(locale);
        self
    }

    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            slug: None,
            schema: Schema::new().into_schema(),
            badge: None,
            badge_color: None,
            icon: None,
            visible: Closure::value(true),
            disabled: Closure::value(false),
            closable: Closure::value(true),
            group: None,
            locale: None,
            mark: None,
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 本页签在 URL 里的取值，也是关闭 action 收到的参数。缺省是下标，声明之后地址变成可读的 `?settings_tab=security`。
    pub fn slug(mut self, slug: impl IntoClosure<String>) -> Self {
        self.slug = Some(slug.into_closure());
        self
    }

    /// 所属分组的名字。相邻且同名的页签包进同一个带底色的外框，颜色按组轮换；空串等于不分组。组名显示在外框最前面。
    pub fn group(mut self, name: impl IntoClosure<String>) -> Self {
        self.group = Some(name.into_closure());
        self
    }

    /// 页签右侧的角标文字；空串不渲染。
    pub fn badge(mut self, badge: impl IntoClosure<String>) -> Self {
        self.badge = Some(badge.into_closure());
        self
    }

    /// 角标的语义色。
    pub fn badge_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.badge_color = Some(color.into_closure());
        self
    }

    /// 页签标题左侧的图标，接受内置图标或 [`PreEscaped`] 包装的自定义 SVG。
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    layout_visibility_builders!();

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    /// 可编辑卡片形态下本页签不带关闭按钮；缺省每个页签都能关闭。
    pub fn without_close_button(self) -> Self {
        self.without_close_button_if(true)
    }

    pub fn without_close_button_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.closable = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub(super) fn slug_value(&self, index: usize, ctx: &ClosureCtx<'_>) -> String {
        match &self.slug {
            Some(slug) => token(&slug.get(ctx), "tab"),
            None => index.to_string(),
        }
    }
}
