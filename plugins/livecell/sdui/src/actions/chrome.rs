//! action 的通用外壳：`ActionChrome` 只持有 `Button`、`Link`、`Action` 与 `ActionGroup`
//! 共用的展示、授权与快捷键状态，自己不产出任何元素，由持有它的类型决定挂到哪个标签上。

use super::keybinding::keydown_expression;
use crate::schema::{
    Closure, ClosureCtx, Color, ElementKind, IconPosition, IntoClosure, Size, Variant,
};
use crate::{Assets, Html, HtmlAttributes, HtmlSpan, ToHtml, Viewer};

/// action 的通用 chrome 载体，本身不是 action。自定义 action 把它作为名为 `chrome` 的成员，
/// 再用 `action_chrome_builders!` 或 `action_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct ActionChrome {
    pub label: Closure<String>,
    /// 只保留可访问名而不渲染文字，图标按钮用它。
    pub hidden_label: Closure<bool>,
    pub visible: Closure<bool>,
    /// 授权判定，读 `ClosureCtx::viewer()`。与 `visible` 同时成立才渲染。
    pub authorize: Closure<bool>,
    pub icon: Option<Closure<Html>>,
    pub icon_position: IconPosition,
    pub tooltip: Option<Closure<String>>,
    pub badge: Option<Closure<String>>,
    pub badge_color: Option<Closure<Color>>,
    /// 形如 `mod+s` 的快捷键声明，渲染时编译成 Alpine keydown 表达式。
    pub keybindings: Vec<String>,
    pub color: Closure<Color>,
    pub size: Closure<Size>,
    pub variant: Closure<Variant>,
    pub disabled: Closure<bool>,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub alpine: Vec<(Closure<String>, Closure<String>)>,
    pub assets: Assets,
}

impl ActionChrome {
    /// 外部唯一的构造入口。
    pub fn new(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            hidden_label: Closure::value(false),
            visible: Closure::value(true),
            authorize: Closure::value(true),
            icon: None,
            icon_position: IconPosition::Before,
            tooltip: None,
            badge: None,
            badge_color: None,
            keybindings: Vec::new(),
            color: Closure::value(Color::Primary),
            size: Closure::value(Size::Medium),
            variant: Closure::value(Variant::Filled),
            disabled: Closure::value(false),
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            alpine: Vec::new(),
            assets: Assets::default(),
        }
    }

    /// 是否渲染。可见性与授权都成立才为真，任一不成立时调用方返回空 `Html`。
    pub fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx) && self.authorize.get(ctx)
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    /// 控件内容：图标、文字与 badge。`hidden_label` 成立时不渲染文字，
    /// 可访问名改由 `attributes` 写出的 aria-label 提供。
    pub fn content(&self, ctx: &ClosureCtx<'_>) -> Html {
        let icon = self.icon_html(ctx);
        let label = (!self.hidden_label.get(ctx)).then(|| Html::text(&self.label.get(ctx)));
        let mut parts = Vec::new();
        match self.icon_position {
            IconPosition::Before => {
                parts.extend(icon);
                parts.extend(label);
            }
            IconPosition::After => {
                parts.extend(label);
                parts.extend(icon);
            }
        }
        parts.extend(self.badge_html(ctx));
        Html::fragment(parts)
    }

    /// 通用属性：槽位 class、额外 class、颜色、tooltip、可访问名、额外属性与 Alpine 指令。
    /// 不含尺寸与 variant，链接叠上按钮的内边距与字号会整体改变正文排版。
    pub fn attributes(&self, ctx: &ClosureCtx<'_>, kind: ElementKind) -> HtmlAttributes {
        let mut attributes = HtmlAttributes::new().class(kind.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        attributes = attributes.class(self.color.get(ctx).class());
        if let Some(tooltip) = &self.tooltip {
            attributes = attributes.title(tooltip.get(ctx));
        }
        if self.hidden_label.get(ctx) {
            attributes = attributes.aria("label", self.label.get(ctx));
        }
        for (name, value) in &self.extra_attributes {
            attributes = attributes.attr(name.get(ctx), value.get(ctx));
        }
        for (directive, expression) in &self.alpine {
            attributes = attributes.attr(directive.get(ctx), expression.get(ctx));
        }
        attributes
    }

    /// 按钮属性：在通用属性之上补尺寸、variant 与 disabled。
    pub fn control_attributes(&self, ctx: &ClosureCtx<'_>, kind: ElementKind) -> HtmlAttributes {
        let mut attributes = self.attributes(ctx, kind).class(self.size.get(ctx).class());
        if let Some(variant) = self.variant.get(ctx).class() {
            attributes = attributes.class(variant);
        }
        attributes.boolean("disabled", self.disabled.get(ctx))
    }

    /// 快捷键的 Alpine 指令与表达式。调用方把它挂到带 `x-data` 的外壳上，
    /// 表达式经 `x-ref` 回到触发按钮，因此不需要知道按钮的 DOM 结构。
    pub fn keydown_directive(&self) -> Option<(String, String)> {
        keydown_expression(&self.keybindings)
            .map(|expression| ("x-on:keydown.window".to_string(), expression))
    }

    /// 快捷键声明原文，写成 data 属性供样式与提示读取。
    pub fn keybinding_hint(&self) -> Option<String> {
        (!self.keybindings.is_empty()).then(|| self.keybindings.join(" "))
    }

    fn icon_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let icon = self.icon.as_ref()?;
        Some(
            HtmlSpan::new()
                .class(ElementKind::ACTION_ICON.default_classes())
                .aria("hidden", "true")
                .child(icon.get(ctx))
                .to_html(),
        )
    }

    fn badge_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let text = self.badge.as_ref()?.get(ctx);
        if text.is_empty() {
            return None;
        }
        let mut badge = HtmlSpan::new().class(ElementKind::ACTION_BADGE.default_classes());
        if let Some(color) = &self.badge_color {
            badge = badge.class(color.get(ctx).class());
        }
        Some(badge.child(Html::text(&text)).to_html())
    }
}

/// `authorize_viewer` 的闭包适配：把只读 viewer 的判定包成通用的 `Closure<bool>`。
pub fn viewer_authorizer(
    authorize: impl Fn(Option<&Viewer>) -> bool + Send + Sync + 'static,
) -> Closure<bool> {
    Closure::new(move |ctx| authorize(ctx.viewer()))
}
