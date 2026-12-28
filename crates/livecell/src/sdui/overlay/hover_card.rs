//! HoverCard：指针停留或键盘聚焦在目标上时展开的预览卡片。卡片内容由服务端预先渲染，聚焦同样能打开它，键盘用户不会因为没有指针而拿不到这份内容。

use super::{ANCHORED_TRANSITION, OverlayPlacement, hover_data, overlay_style, state_key};
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_style};
use std::time::Duration;

pub struct HoverCard {
    key: Closure<String>,
    target: SchemaNode,
    schema: SchemaSource,
    label: Option<Closure<String>>,
    placement: OverlayPlacement,
    open_delay: Option<Duration>,
    close_delay: Option<Duration>,
}

struct ClosureTarget(Closure<PreEscaped<String>>);

impl SchemaComponent for ClosureTarget {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.0.get(ctx).render_to(sink);
    }
}

impl HoverCard {
    /// `key` 决定卡片 id 与 morph 身份，`target` 是触发区域（可传 `PreEscaped<String>` 或按上下文求值的闭包）。
    pub fn make(
        key: impl IntoClosure<String>,
        target: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        Self::node(
            key,
            SchemaNode::component(ClosureTarget(target.into_closure())),
        )
    }

    /// 触发区域是任意 `SchemaComponent`（如 `Link` 或 `Avatar`）。
    pub fn component(key: impl IntoClosure<String>, target: impl SchemaComponent) -> Self {
        Self::node(key, SchemaNode::component(target))
    }

    /// 触发区域是一段现成的可信 HTML 字符串。
    pub fn raw_html(key: impl IntoClosure<String>, target: impl Into<String>) -> Self {
        Self::node(key, SchemaNode::raw_html(target))
    }

    /// 触发区域是任意实现 `RenderSsr` 的视图。
    pub fn view<V: RenderSsr + Send + Sync + 'static>(
        key: impl IntoClosure<String>,
        target: V,
    ) -> Self {
        Self::node(key, SchemaNode::view(target))
    }

    fn node(key: impl IntoClosure<String>, target: SchemaNode) -> Self {
        Self {
            key: key.into_closure(),
            target,
            schema: Schema::new().into_schema(),
            label: None,
            placement: OverlayPlacement::default(),
            open_delay: None,
            close_delay: None,
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 卡片的可访问名。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    value_builders! {
        placement(placement: OverlayPlacement) => placement = placement;
        /// 指针进入后延迟多久展开，避免指针划过时卡片闪现；覆盖 `--kxed-delay-hover-open`。
        open_delay(delay: Duration) => open_delay = Some(delay);
        /// 指针离开后延迟多久收起，给指针从目标移到卡片上的时间；覆盖 `--kxed-delay-hover-close`。
        close_delay(delay: Duration) => close_delay = Some(delay);
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        let token = state_key(&self.key.get(ctx), "hover-card");
        let card_id = format!("kxed-hover-card-{token}");
        let target_id = format!("{card_id}-target");
        let mut card_attrs = AttrBag::new()
            .id(&card_id)
            .class("kxed-overlay-panel kxed-hover-card-panel")
            .data("placement", self.placement.token())
            .role("dialog")
            .attr("x-show", "open")
            .attr("x-cloak", "");
        for (name, value) in ANCHORED_TRANSITION {
            card_attrs = card_attrs.attr(name, value);
        }
        match self
            .label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|label| !label.is_empty())
        {
            Some(label) => {
                card_attrs = card_attrs.aria("label", label);
            }
            None => {
                card_attrs = card_attrs.aria("labelledby", &target_id);
            }
        }
        let target_attrs = AttrBag::new()
            .id(&target_id)
            .class("kxed-hover-card-target")
            .aria("haspopup", "dialog")
            .aria("controls", &card_id)
            .attr("x-bind:aria-expanded", "open ? 'true' : 'false'");
        let anchor_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-hover-card")
            .data("livecell-key", format!("hover-card:{token}"))
            .attr("x-data", hover_data(self.open_delay, self.close_delay))
            .attr("x-on:mouseenter", "enter()")
            .attr("x-on:mouseleave", "leave()")
            .attr("x-on:focusin", "focusIn()")
            .attr("x-on:focusout", "focusOut($event)")
            .attr("x-on:keydown.escape", "escape($event)");
        let target = Lazy::new(|sink: &mut RenderSink<'_>| {
            self.target.render(ctx, sink);
        });
        let body = Lazy::new(|sink: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, sink);
        });
        crate::view! {
            <div ..anchor_attrs>
                <span ..target_attrs>{target}</span>
                <div ..card_attrs>{body}</div>
            </div>
        }
        .render_to(sink);
        push_style(sink, overlay_style());
    }
}

crate::sdui::schema::impl_schema_render!(HoverCard);
