//! `section_items`：条目画成与 `Section` 同一套的区块，标题带放排序键、图标、名称与条目字段，正文可按条件收起。

use super::actions::item_shell_attrs;
use super::{ItemPlan, Repeater, RepeaterItem};
use crate::sdui::layouts::{effective_condition, toggled};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, SchemaSource, Surface, nested::RenderedPaths, prepared::PreparedField,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, view};

impl Repeater {
    /// 渲染与收集共用：标题带字段和正文字段都要参与校验与提交，正文另受 `item_body_visible_when` 约束。
    pub(super) fn render_item_fields(
        &self,
        body: &SchemaSource,
        item_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if let Some(header) = self.section_header() {
            header.get(item_ctx).render(item_ctx, sink);
        }
        self.render_item_body_fields(body, item_ctx, sink);
    }

    fn section_header(&self) -> Option<&SchemaSource> {
        self.item_header.as_ref().filter(|_| self.section_items)
    }

    fn render_item_body_fields(
        &self,
        body: &SchemaSource,
        item_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let own = self
            .item_body_visible_when
            .as_ref()
            .filter(|_| self.section_items);
        let condition = effective_condition(item_ctx, own);
        let body_ctx = condition
            .as_ref()
            .map(|condition| item_ctx.with_condition(condition))
            .unwrap_or(*item_ctx);
        body.get(&body_ctx).render(&body_ctx, sink);
    }

    pub(super) fn render_section_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        items: &[RepeaterItem],
        keys: &[String],
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
    ) {
        for (index, (item, key)) in items.iter().zip(keys).enumerate() {
            let scope = format!("{}.{}", prepared.name, index);
            let item_ctx = self.field.lock_items(ctx, ctx.for_scope(&scope));
            let ((header, body), rendered) =
                RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                    let header = self.section_header().map(|header| {
                        let slot_ctx = item_ctx.shaped_if(false);
                        crate::sdui::render_with_assets(|s| {
                            header.get(&slot_ctx).render(&slot_ctx, s);
                        })
                    });
                    let body = crate::sdui::render_with_assets(|s| {
                        self.render_item_body_fields(&item.schema, item_ctx, s);
                    });
                    (header, body)
                });
            let label = self.item_label_for(item, &item_ctx);
            let actions = self
                .build_item_actions(prepared, ctx, index, key, rendered, plan)
                .named(label.clone());
            let shell_attrs = item_shell_attrs(
                ElementKind::REPEATER_ITEM,
                prepared,
                key,
                &actions.item,
                index,
                plan,
                sink,
            )
            .class(ElementKind::SECTION.default_classes())
            .data(Surface::DATA, Surface::Auto.name());

            let mut body_attrs = AttrBag::new().class(ElementKind::SECTION_BODY.default_classes());
            if let Some(condition) = &self.item_body_visible_when {
                body_attrs = toggled(condition, body_attrs, &item_ctx);
            }

            let icon = self.item_icon.as_ref().map(|icon| icon.get(&item_ctx));
            let dot = self.item_dot(&item_ctx);
            let status = self.item_status_parts(&item_ctx);
            let has_item_buttons =
                plan.cloneable || plan.deletable || self.custom_item_actions().is_some();
            let has_suffix = header.is_some() || has_item_buttons;
            if let Some((_, assets)) = &header {
                sink.merge_assets(assets);
            }
            sink.merge_assets(&body.1);
            sink.render(view! {
                <section ..shell_attrs>
                    <div class={ElementKind::SECTION_HEADER.default_classes()}>
                        <div class="kxed-section-title">
                            {Lazy::new(|s| actions.render_order_group(plan, ctx, s))}
                            @if let Some(icon) = &icon {
                                <span class="kxed-section-icon" aria-hidden="true">{PreEscaped(icon.0.as_str())}</span>
                            }
                            @if let Some(dot) = &dot {
                                <span class="kxed-repeater-dot" style=format!("--kxed-repeater-dot-color:{dot}") aria-hidden="true"></span>
                            }
                            @if let Some(label) = &label {
                                <h2>{label.as_str()}</h2>
                            }
                            @if has_suffix || status.is_some() {
                                <div class="kxed-section-suffix">
                                    @if let Some((text, color)) = &status {
                                        <span class="kxed-repeater-status" style=format!("--kxed-repeater-status-color:{color}")>{text.as_str()}</span>
                                    }
                                    @if let Some((html, _)) = &header {
                                        {PreEscaped(html.as_str())}
                                    }
                                    @if has_item_buttons {
                                        <div class={ElementKind::REPEATER_ACTIONS.default_classes()}>
                                            {Lazy::new(|s| actions.render_item_buttons(
                                                plan,
                                                ctx,
                                                &item_ctx,
                                                self.custom_item_actions(),
                                                s,
                                            ))}
                                        </div>
                                    }
                                </div>
                            }
                        </div>
                    </div>
                    <div ..body_attrs>{PreEscaped(body.0.as_str())}</div>
                </section>
            });
        }
    }
}
