//! Spin 与 LoadingOverlay：加载指示。可见性有两个来源：服务端求值的 `spinning`/`visible`，或 runtime 已实现的在途命令态（`data-livecell-loading` 加 target），后者不需要任何往返，命令发出即显示、响应到达即隐藏。

use super::{progress_style, write_screen_reader_text};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource, Size};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, StateAttrs};

/// 指示器何时可见。
#[derive(Clone)]
enum Visibility {
    Server(Closure<bool>),
    InFlight(StateAttrs),
}

impl Visibility {
    fn in_flight(targets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::InFlight(StateAttrs::loading().targets(targets))
    }

    /// 服务端判定为不可见时返回 `None`；在途态总是渲染，由 runtime 接管 `hidden`。
    fn attributes(&self, ctx: &ClosureCtx<'_>, class: &str) -> Option<AttrBag> {
        match self {
            Self::Server(visible) => visible.get(ctx).then(|| AttrBag::new().class(class)),
            Self::InFlight(state) => Some(
                state.apply(
                    AttrBag::new()
                        .class(class)
                        .boolean("hidden", true)
                        .aria("hidden", "true"),
                ),
            ),
        }
    }

    const fn is_server(&self) -> bool {
        matches!(self, Self::Server(_))
    }
}

fn render_indicator(size: Size, label: &str, tip: Option<&str>, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new().class("kxed-spin");
    if let Some(size) = size.data_value() {
        attrs = attrs.data(Size::DATA, size);
    }
    let sr = Lazy::new(|s: &mut RenderSink<'_>| write_screen_reader_text(label, s));
    let sr_ref = &sr;
    crate::view! {
        <span role="status" aria-live="polite" ..attrs>
            <span class="kxed-spin-dot" aria-hidden="true"></span>
            @if let Some(tip) = tip {
                <span class="kxed-spin-tip">{tip}</span>
            } else {
                {sr_ref}
            }
        </span>
    }
    .render_to(sink);
}

pub struct Spin {
    visibility: Visibility,
    label: Closure<String>,
    tip: Option<Closure<String>>,
    silent: bool,
    size: Closure<Size>,
    content: Option<SchemaSource>,
}

impl Default for Spin {
    fn default() -> Self {
        Self::make()
    }
}

impl Spin {
    /// 始终转动的指示器。
    pub fn make() -> Self {
        Self {
            visibility: Visibility::Server(Closure::value(true)),
            label: crate::sdui::i18n::msg("sdui-loading"),
            tip: None,
            silent: false,
            size: Closure::value(Size::Md),
            content: None,
        }
    }

    /// 只画转动的圆点，`label` 仍读给读屏。缺省会把 `label` 写在圆点旁，孤立的圆点读不出在等什么；上下文已经说明在加载的地方（按钮内、行内）才用它。
    pub fn silent(mut self) -> Self {
        self.silent = true;
        self
    }

    /// 由服务端判定是否在加载，例如 `TableState` 的加载状态。
    pub fn spinning(mut self, spinning: impl IntoClosure<bool>) -> Self {
        self.visibility = Visibility::Server(spinning.into_closure());
        self
    }

    /// 给定动作或字段的命令在途时显示；不给 target 时任何命令在途都显示。
    pub fn while_loading(mut self, targets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.visibility = Visibility::in_flight(targets);
        self
    }

    /// 圆点旁的说明与读屏文案，默认 `Loading`；设置了 `tip` 时说明以 tip 为准。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 指示器下方的可见说明。
    pub fn tip(mut self, tip: impl IntoClosure<String>) -> Self {
        self.tip = Some(tip.into_closure());
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 被遮住的内容。加载时内容保留但变淡，指示器叠在上面。
    pub fn content(mut self, schema: impl IntoSchema) -> Self {
        self.content = Some(schema.into_schema());
        self
    }

    fn render_spinner(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let label = self.label.get(ctx);
        let tip = match &self.tip {
            Some(tip) => Some(tip.get(ctx)),
            None => (!self.silent).then(|| label.clone()),
        };
        render_indicator(self.size.get(ctx), &label, tip.as_deref(), sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(content) = &self.content else {
            let Some(host_attrs) = self.visibility.attributes(ctx, "kxed-spin-host") else {
                return;
            };
            let spinner = Lazy::new(|s: &mut RenderSink<'_>| self.render_spinner(ctx, s));
            crate::view! {
                <span ..host_attrs>{spinner}</span>
            }
            .render_to(sink);
            push_style(sink, progress_style());
            return;
        };
        let overlay_attrs = self.visibility.attributes(ctx, "kxed-spin-overlay");
        let mut container_attrs = AttrBag::new().class("kxed-spin-container");
        if overlay_attrs.is_some() && self.visibility.is_server() {
            container_attrs = container_attrs.aria("busy", "true").data("spinning", "");
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            content.get(ctx).render(ctx, s);
        });
        let overlay = overlay_attrs.map(|overlay_attrs| {
            Lazy::new(move |s: &mut RenderSink<'_>| {
                let spinner = Lazy::new(|s2: &mut RenderSink<'_>| self.render_spinner(ctx, s2));
                let attrs_ref = &overlay_attrs;
                crate::view! {
                    <div ..attrs_ref>{spinner}</div>
                }
                .render_to(s);
            })
        });
        crate::view! {
            <div ..container_attrs>
                <div class="kxed-spin-content">{body}</div>
                @if let Some(ref overlay) = overlay {
                    {overlay}
                }
            </div>
        }
        .render_to(sink);
        push_style(sink, progress_style());
    }
}

crate::sdui::schema::impl_schema_render!(Spin);

/// 覆盖整个父容器的加载层。不带 `content` 时父元素需要 `position: relative`。
pub struct LoadingOverlay {
    visibility: Visibility,
    label: Closure<String>,
    content: Option<SchemaSource>,
}

impl Default for LoadingOverlay {
    fn default() -> Self {
        Self::make()
    }
}

impl LoadingOverlay {
    pub fn make() -> Self {
        Self {
            visibility: Visibility::Server(Closure::value(true)),
            label: crate::sdui::i18n::msg("sdui-loading"),
            content: None,
        }
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visibility = Visibility::Server(visible.into_closure());
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visibility = Visibility::Server(Closure::new(move |ctx| !hidden.get(ctx)));
        self
    }

    pub fn while_loading(mut self, targets: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.visibility = Visibility::in_flight(targets);
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 被覆盖的内容，组件自己提供定位容器。
    pub fn content(mut self, schema: impl IntoSchema) -> Self {
        self.content = Some(schema.into_schema());
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let overlay_attrs = self.visibility.attributes(ctx, "kxed-loading-overlay");
        let Some(content) = &self.content else {
            let Some(overlay_attrs) = overlay_attrs else {
                return;
            };
            let label = self.label.get(ctx);
            let indicator = Lazy::new(|s: &mut RenderSink<'_>| {
                render_indicator(Size::Lg, &label, None, s);
            });
            crate::view! {
                <div ..overlay_attrs>
                    <div class="kxed-loading-overlay-backdrop"></div>
                    {indicator}
                </div>
            }
            .render_to(sink);
            push_style(sink, progress_style());
            return;
        };
        let mut container_attrs = AttrBag::new().class("kxed-loading-container");
        if overlay_attrs.is_some() && self.visibility.is_server() {
            container_attrs = container_attrs.aria("busy", "true");
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            content.get(ctx).render(ctx, s);
        });
        let overlay = overlay_attrs.map(|overlay_attrs| {
            let label = self.label.get(ctx);
            Lazy::new(move |s: &mut RenderSink<'_>| {
                let indicator = Lazy::new(|s2: &mut RenderSink<'_>| {
                    render_indicator(Size::Lg, &label, None, s2);
                });
                let attrs_ref = &overlay_attrs;
                crate::view! {
                    <div ..attrs_ref>
                        <div class="kxed-loading-overlay-backdrop"></div>
                        {indicator}
                    </div>
                }
                .render_to(s);
            })
        });
        crate::view! {
            <div ..container_attrs>
                {body}
                @if let Some(ref overlay) = overlay {
                    {overlay}
                }
            </div>
        }
        .render_to(sink);
        push_style(sink, progress_style());
    }
}

crate::sdui::schema::impl_schema_render!(LoadingOverlay);
