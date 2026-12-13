//! Spin 与 LoadingOverlay：加载指示。可见性有两个来源：服务端求值的 `spinning`/`visible`，或 runtime 已实现的在途命令态（`data-livecell-loading` 加 target），后者不需要任何往返，命令发出即显示、响应到达即隐藏。

use super::{progress_style, screen_reader_text};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource, Size};
use crate::sdui::{stylesheet, AttrBag, AttrBagExt, RenderSsr, StateAttrs};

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

fn indicator(size: Size, label: String, tip: Option<String>) -> impl crate::View {
    let mut attrs = AttrBag::new().class("kxed-spin");
    if let Some(size) = size.data_value() {
        attrs = attrs.data(Size::DATA, size);
    }
    crate::view! {
        <span role="status" aria-live="polite" ..attrs>
            <span class="kxed-spin-dot" aria-hidden="true"></span>
            @if let Some(ref tip) = tip {
                <span class="kxed-spin-tip">{tip}</span>
            } else {
                {screen_reader_text(&label)}
            }
        </span>
    }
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

    fn spinner(&self, ctx: &ClosureCtx<'_>) -> impl crate::View {
        let label = self.label.get(ctx);
        let tip = match &self.tip {
            Some(tip) => Some(tip.get(ctx)),
            None => (!self.silent).then(|| label.clone()),
        };
        indicator(self.size.get(ctx), label, tip)
    }

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let host = self.content.is_none();
        let class = if host {
            "kxed-spin-host"
        } else {
            "kxed-spin-overlay"
        };
        let mut attrs = self.visibility.attributes(ctx, class);
        let visible = attrs.is_some();
        let busy = visible && self.visibility.is_server();
        let standalone = if host {
            attrs.take().map(|attrs| {
                let spinner = self.spinner(ctx);
                crate::view! { <span ..attrs>{spinner}</span> }
            })
        } else {
            None
        };
        let container = self.content.as_ref().map(|content| {
            let mut container_attrs = AttrBag::new().class("kxed-spin-container");
            if busy {
                container_attrs = container_attrs.aria("busy", "true").data("spinning", "");
            }
            let overlay = attrs.map(|attrs| {
                let spinner = self.spinner(ctx);
                crate::view! { <div ..attrs>{spinner}</div> }
            });
            crate::view! {
                <div ..container_attrs>
                    <div class="kxed-spin-content">{content.view_in(ctx)}</div>
                    {overlay}
                </div>
            }
        });
        (
            standalone,
            container,
            (!host || visible).then(|| stylesheet(progress_style())),
        )
    }
}

crate::sdui::schema::impl_schema_render!(view Spin);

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

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let attrs = self.visibility.attributes(ctx, "kxed-loading-overlay");
        let busy = attrs.is_some() && self.visibility.is_server();
        let overlay = attrs.map(|attrs| {
            let spinner = indicator(Size::Lg, self.label.get(ctx), None);
            crate::view! {
                <div ..attrs>
                    <div class="kxed-loading-overlay-backdrop"></div>
                    {spinner}
                </div>
            }
        });
        let visible = self.content.is_some() || overlay.is_some();
        let mut overlay = overlay;
        let container = self.content.as_ref().map(|content| {
            let mut attrs = AttrBag::new().class("kxed-loading-container");
            if busy {
                attrs = attrs.aria("busy", "true");
            }
            let layer = overlay.take();
            crate::view! {
                <div ..attrs>
                    {content.view_in(ctx)}
                    {layer}
                </div>
            }
        });
        (
            overlay,
            container,
            visible.then(|| stylesheet(progress_style())),
        )
    }
}

crate::sdui::schema::impl_schema_render!(view LoadingOverlay);
