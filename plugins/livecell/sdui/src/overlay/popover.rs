//! Popover：点击触发按钮后贴着它展开的非模态面板，内容是服务端预先渲染的任意 schema。
//! 面板不拦截页面其余部分，焦点离开锚点或按 Escape 就收起，收起时焦点回到触发按钮。

use super::{overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::actions::chrome::ActionChrome;
use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::{Button, Html, HtmlDiv, HtmlP, ToHtml};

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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for Popover {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(context) {
            return Html::default();
        }
        let label = self.chrome.label_text(context);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| label.clone(), |key| key.get(context));
        let token = state_key(&key, "popover");
        let panel_id = format!("kxed-popover-{token}");
        let tooltip_key = format!("{panel_id}-tooltip");
        let mut trigger = Button::from_chrome(self.chrome.clone())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-on:click", "toggle('first')")
            .alpine("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .extra_attribute("aria-controls", panel_id.clone());
        if let Some(id) = self.chrome.dropdown_tooltip_id(context, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        let mut panel = HtmlDiv::new()
            .id(&panel_id)
            .class("kxed-overlay-panel kxed-popover-panel")
            .data("placement", self.placement.token())
            .role("dialog")
            .tabindex(-1)
            .attr("x-ref", PANEL_REF)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        for (name, value) in ANCHORED_TRANSITION {
            panel = panel.attr(name, value);
        }
        match &self.heading {
            Some(heading) => {
                let heading_id = format!("{panel_id}-heading");
                panel = panel.aria("labelledby", &heading_id).child(
                    HtmlP::new()
                        .id(&heading_id)
                        .class("kxed-popover-heading")
                        .child(Html::text(&heading.get(context))),
                );
            }
            None => panel = panel.aria("label", label),
        }
        panel = panel.child(
            HtmlDiv::new()
                .class("kxed-popover-body")
                .child(self.schema.get(context).render(context)),
        );
        let popover = HtmlDiv::new()
            .class("kxed-overlay-anchor kxed-popover")
            .data("livecell-key", format!("popover:{token}"))
            .attr(
                "x-data",
                format!("kxedDisclosure({{trigger: '{TRIGGER_REF}', panel: '{PANEL_REF}'}})"),
            )
            .attr("x-on:click.outside", "close()")
            .attr("x-on:focusout", "focusOut($event)")
            .attr("x-on:keydown.escape", "escape($event)")
            .child(trigger.render_control(context))
            .child(panel)
            .to_html()
            .style(overlay_style())
            .with_assets(&self.chrome.assets);
        self.chrome
            .with_dropdown_tooltip(context, &tooltip_key, popover)
    }
}

crate::action_chrome_builders!(Popover);
crate::action_control_builders!(Popover);
