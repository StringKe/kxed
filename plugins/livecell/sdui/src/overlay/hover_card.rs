//! HoverCard：指针停留或键盘聚焦在目标上时展开的预览卡片。卡片内容由服务端预先渲染，
//! 聚焦同样能打开它，键盘用户不会因为没有指针而拿不到这份内容。

use super::{hover_data, overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml};
use std::time::Duration;

pub struct HoverCard {
    key: Closure<String>,
    target: Closure<Html>,
    schema: SchemaSource,
    label: Option<Closure<String>>,
    placement: OverlayPlacement,
    open_delay: Option<Duration>,
    close_delay: Option<Duration>,
}

impl HoverCard {
    /// `key` 决定卡片 id 与 morph 身份，`target` 是触发区域，通常是一个链接或头像。
    pub fn make(key: impl IntoClosure<String>, target: impl IntoClosure<Html>) -> Self {
        Self {
            key: key.into_closure(),
            target: target.into_closure(),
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

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 指针进入后延迟多久展开，避免指针划过时卡片闪现；覆盖 `--kxed-delay-hover-open`。
    pub fn open_delay(mut self, delay: Duration) -> Self {
        self.open_delay = Some(delay);
        self
    }

    /// 指针离开后延迟多久收起，给指针从目标移到卡片上的时间；覆盖 `--kxed-delay-hover-close`。
    pub fn close_delay(mut self, delay: Duration) -> Self {
        self.close_delay = Some(delay);
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for HoverCard {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let token = state_key(&self.key.get(context), "hover-card");
        let card_id = format!("kxed-hover-card-{token}");
        let mut card = HtmlDiv::new()
            .id(&card_id)
            .class("kxed-overlay-panel kxed-hover-card-panel")
            .data("placement", self.placement.token())
            .role("dialog")
            .attr("x-show", "open")
            .attr("x-cloak", "");
        for (name, value) in ANCHORED_TRANSITION {
            card = card.attr(name, value);
        }
        card = card.child(self.schema.get(context).render(context));
        if let Some(label) = &self.label {
            card = card.aria("label", label.get(context));
        }
        HtmlDiv::new()
            .class("kxed-overlay-anchor kxed-hover-card")
            .data("livecell-key", format!("hover-card:{token}"))
            .attr("x-data", hover_data(self.open_delay, self.close_delay))
            .attr("x-on:mouseenter", "enter()")
            .attr("x-on:mouseleave", "leave()")
            .attr("x-on:focusin", "focusIn()")
            .attr("x-on:focusout", "focusOut($event)")
            .attr("x-on:keydown.escape", "escape($event)")
            .child(
                HtmlSpan::new()
                    .class("kxed-hover-card-target")
                    .child(self.target.get(context)),
            )
            .child(card)
            .to_html()
            .style(overlay_style())
    }
}
