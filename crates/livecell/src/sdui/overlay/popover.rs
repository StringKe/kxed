//! Popover：点击触发按钮后贴着它展开的非模态面板，内容是服务端预先渲染的任意 schema。面板不拦截页面其余部分，焦点离开锚点或按 Escape 就收起，收起时焦点回到触发按钮。

use super::{ANCHORED_TRANSITION, OverlayPlacement, overlay_style, state_key};
use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaSource};
use crate::sdui::{
    AttrBag, AttrBagExt, Button, Lazy, RenderSink, RenderSsr, push_assets, push_style,
};

const PANEL_REF: &str = "kxedPopoverPanel";
const TRIGGER_REF: &str = "kxedPopoverTrigger";

pub struct Popover {
    chrome: ActionChrome,
    key: Option<Closure<String>>,
    heading: Option<Closure<String>>,
    schema: SchemaSource,
    placement: OverlayPlacement,
}

impl Popover {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            chrome: ActionChrome::new(label),
            key: None,
            heading: None,
            schema: Schema::new().into_schema(),
            placement: OverlayPlacement::default(),
        }
    }

    /// 页面上的唯一标识，决定面板 id 与 morph 身份。默认取触发按钮文字。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    /// 面板标题，同时是面板的可访问名；缺省时面板以触发按钮文字命名。
    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let label = self.chrome.label_text(ctx);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| label.clone(), |key| key.get(ctx));
        let token = state_key(&key, "popover");
        let panel_id = format!("kxed-popover-{token}");
        let tooltip_key = format!("{panel_id}-tooltip");
        let mut trigger = Button::from_chrome(self.chrome.clone())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-on:click", "toggle('first')")
            .alpine("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .extra_attribute("aria-controls", panel_id.clone());
        if let Some(id) = self.chrome.dropdown_tooltip_id(ctx, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        let mut panel_attrs = AttrBag::new()
            .id(&panel_id)
            .class("kxed-overlay-panel kxed-popover-panel")
            .data("placement", self.placement.token())
            .role("dialog")
            .tabindex(-1)
            .attr("x-ref", PANEL_REF)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        for (name, value) in ANCHORED_TRANSITION {
            panel_attrs = panel_attrs.attr(name, value);
        }
        let heading = self.heading.as_ref().map(|heading| {
            let heading_id = format!("{panel_id}-heading");
            (heading_id, heading.get(ctx))
        });
        match &heading {
            Some((heading_id, _)) => {
                panel_attrs = panel_attrs.aria("labelledby", heading_id);
            }
            None => {
                panel_attrs = panel_attrs.aria("label", label);
            }
        }
        let popover_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-popover")
            .data("livecell-key", format!("popover:{token}"))
            .attr(
                "x-data",
                format!("kxedDisclosure({{trigger: '{TRIGGER_REF}', panel: '{PANEL_REF}'}})"),
            )
            .attr("x-on:click.outside", "close()")
            .attr("x-on:focusout", "focusOut($event)")
            .attr("x-on:keydown.escape", "escape($event)");

        self.chrome.wrap_dropdown_tooltip(
            ctx,
            &tooltip_key,
            Lazy(|sink: &mut RenderSink<'_>| {
                let trigger_view = Lazy::new(|sink: &mut RenderSink<'_>| {
                    sink.render(trigger.control(ctx));
                });
                let body_view = Lazy::new(|sink: &mut RenderSink<'_>| {
                    let body_ctx = ctx.without_position();
                    self.schema.get(&body_ctx).render(&body_ctx, sink);
                });
                let popover_attrs_ref = &popover_attrs;
                let panel_attrs_ref = &panel_attrs;
                let heading_ref = heading
                    .as_ref()
                    .map(|(id, text)| (id.as_str(), text.as_str()));
                crate::view! {
                    <div ..popover_attrs_ref>
                        {trigger_view}
                        <div ..panel_attrs_ref>
                            @if let Some((heading_id, text)) = heading_ref {
                                <p id={heading_id} class="kxed-popover-heading">{text}</p>
                            }
                            <div class="kxed-popover-body">{body_view}</div>
                        </div>
                    </div>
                }
                .render_to(sink);
                push_style(sink, overlay_style());
                push_assets(sink, &self.chrome.assets);
            }),
            sink,
        );
    }
}

crate::sdui::schema::impl_schema_render!(Popover);

crate::sdui::action_chrome_builders!(Popover);
crate::sdui::action_hidden_label_builders!(Popover);
crate::sdui::action_control_builders!(Popover);
