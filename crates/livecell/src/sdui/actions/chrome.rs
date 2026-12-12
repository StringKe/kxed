//! action 的通用外壳：`ActionChrome` 只持有 `Button`、`Link`、`Action` 与 `ActionGroup` 共用的展示、授权与快捷键状态，自己不产出任何元素，由持有它的类型决定挂到哪个标签上。

use super::keybinding::shortcut_bindings;
use crate::sdui::overlay::{hashed_key, tooltip_id};
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ElementKind, IconPosition, IntoClosure, Size, Variant,
};
use crate::sdui::{
    write_el, Assets, AttrBag, AttrBagExt, HtmlBuffer, PreEscaped, RenderSink, RenderSsr, Tooltip,
    Viewer,
};

/// action 的通用 chrome 载体，本身不是 action。自定义 action 把它作为名为 `chrome` 的成员，再用 `action_chrome_builders!` 或 `action_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct ActionChrome {
    pub label: Closure<String>,
    /// 只保留可访问名而不渲染文字，图标按钮用它。
    pub hidden_label: Closure<bool>,
    pub visible: Closure<bool>,
    /// 授权判定，读 `ClosureCtx::viewer()`。与 `visible` 同时成立才渲染。
    pub authorize: Closure<bool>,
    pub icon: Option<Closure<PreEscaped<String>>>,
    pub icon_position: IconPosition,
    pub tooltip: Option<Closure<String>>,
    pub badge: Option<Closure<String>>,
    pub badge_color: Option<Closure<Color>>,
    /// 形如 `mod+s` 的快捷键声明，渲染成触发按钮上的 `data-livecell-shortcut`。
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
            color: Closure::value(Color::Default),
            size: Closure::value(Size::Md),
            variant: Closure::value(Variant::Filled),
            disabled: Closure::value(false),
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            alpine: Vec::new(),
            assets: Assets::default(),
        }
    }

    /// 是否渲染。可见性与授权都成立才为真，任一不成立时调用方直接返回不写输出。
    pub fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx) && self.authorize.get(ctx)
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    /// 控件内容：图标、文字与 badge。`hidden_label` 成立时不渲染文字，可访问名改由 `attributes` 写出的 aria-label 提供。
    pub fn content(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let show_label = !self.hidden_label.get(ctx);
        match self.icon_position {
            IconPosition::Before => {
                self.write_icon(ctx, sink);
                if show_label {
                    sink.buf.push_escaped(&self.label.get(ctx));
                }
            }
            IconPosition::After => {
                if show_label {
                    sink.buf.push_escaped(&self.label.get(ctx));
                }
                self.write_icon(ctx, sink);
            }
        }
        self.write_badge(ctx, sink);
    }

    /// 通用属性：槽位 class、额外 class、颜色、可访问名、额外属性与 Alpine 指令。tooltip 不是属性，由 `wrap_tooltip` 包在渲染好的控件外；不含尺寸与 variant，链接叠上按钮的内边距与字号会整体改变正文排版。
    pub fn attributes(&self, ctx: &ClosureCtx<'_>, kind: ElementKind) -> AttrBag {
        let mut attributes = AttrBag::new().class(kind.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        attributes = attributes.class(self.color.get(ctx).class());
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

    /// 按钮属性：在通用属性之上补 `data-kxed-size`、variant 与 disabled。
    pub fn control_attributes(&self, ctx: &ClosureCtx<'_>, kind: ElementKind) -> AttrBag {
        let mut attributes = self.size.get(ctx).apply(self.attributes(ctx, kind));
        if let Some(variant) = self.variant.get(ctx).class() {
            attributes = attributes.class(variant);
        }
        attributes.boolean("disabled", self.disabled.get(ctx))
    }

    /// 把 `tooltip` 写成包在控件外的 SDUI `Tooltip`，说明关联到控件根元素；没有说明时原样渲染控件。自定义 action 渲染完自己的按钮或链接后调用它，悬停说明因此与内置 action 是同一种。
    /// id 由说明、ctx 的名字与控件 markup 导出：表格行动作的 ctx 名字是本表命名空间加行键，同一页两张表里行参数相同的同一个动作，说明 id 也不同。
    pub fn wrap_tooltip(
        &self,
        ctx: &ClosureCtx<'_>,
        control: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(text) = self.tooltip_text(ctx) else {
            control.render_to(sink);
            return;
        };
        let mut control_buf = HtmlBuffer::new();
        {
            let mut control_sink = RenderSink::new(&mut control_buf, sink.assets);
            control.render_to(&mut control_sink);
        }
        let control_html = control_buf.into_string();
        let key = format!(
            "action-{}",
            hashed_key(&format!("{text}\u{0}{}\u{0}{control_html}", ctx.name()))
        );
        Tooltip::raw_html(text, control_html)
            .key(key)
            .class(ElementKind::ACTION_TOOLTIP.default_classes())
            .render_with_context(ctx, sink);
    }

    /// 下拉组件的根是带菜单状态的容器，触发按钮不能单独包进 Tooltip（说明的 `open` 会遮住菜单的 `open`）：说明包住整个下拉，`aria-describedby` 由调用方按 `dropdown_tooltip_id` 写到触发按钮上。
    pub(crate) fn wrap_dropdown_tooltip(
        &self,
        ctx: &ClosureCtx<'_>,
        key: &str,
        dropdown: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(text) = self.tooltip_text(ctx) else {
            dropdown.render_to(sink);
            return;
        };
        let mut dropdown_buf = HtmlBuffer::new();
        {
            let mut dropdown_sink = RenderSink::new(&mut dropdown_buf, sink.assets);
            dropdown.render_to(&mut dropdown_sink);
        }
        let dropdown_html = dropdown_buf.into_string();
        Tooltip::raw_html(text, dropdown_html)
            .key(key.to_string())
            .described_inside()
            .class(ElementKind::ACTION_TOOLTIP.default_classes())
            .render_with_context(ctx, sink);
    }

    pub(crate) fn dropdown_tooltip_id(&self, ctx: &ClosureCtx<'_>, key: &str) -> Option<String> {
        self.tooltip_text(ctx).map(|_| tooltip_id(key))
    }

    fn tooltip_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let text = self.tooltip.as_ref()?.get(ctx);
        (!text.is_empty()).then_some(text)
    }

    /// 写进触发按钮 `data-livecell-shortcut` 的绑定 JSON 数组；没有可用绑定时为 `None`。
    pub fn shortcut_bindings(&self) -> Option<String> {
        shortcut_bindings(&self.keybindings)
    }

    /// 快捷键声明原文，写成 data 属性供样式与提示读取。
    pub fn keybinding_hint(&self) -> Option<String> {
        (!self.keybindings.is_empty()).then(|| self.keybindings.join(" "))
    }

    fn write_icon(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(icon) = &self.icon else {
            return;
        };
        let attrs = AttrBag::new()
            .class(ElementKind::ACTION_ICON.default_classes())
            .aria("hidden", "true");
        write_el(sink, "span", &attrs, |sink| {
            icon.get(ctx).render_to(sink);
        });
    }

    fn write_badge(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(badge) = &self.badge else {
            return;
        };
        let text = badge.get(ctx);
        if text.is_empty() {
            return;
        }
        let mut attrs = AttrBag::new().class(ElementKind::ACTION_BADGE.default_classes());
        if let Some(color) = &self.badge_color {
            attrs = attrs.class(color.get(ctx).class());
        }
        write_el(sink, "span", &attrs, |sink| {
            sink.buf.push_escaped(&text);
        });
    }
}

/// `authorize_viewer` 的闭包适配：把只读 viewer 的判定包成通用的 `Closure<bool>`。
pub fn viewer_authorizer(
    authorize: impl Fn(Option<&Viewer>) -> bool + Send + Sync + 'static,
) -> Closure<bool> {
    Closure::new(move |ctx| authorize(ctx.viewer()))
}
