use super::actions::{item_shell_attrs, render_toggle_button};
use super::{ItemPlan, Repeater, RepeaterItem};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, SchemaComponent, nested::RenderedPaths, prepared::PreparedField,
};
use crate::sdui::value::css_color;
use crate::sdui::{Lazy, RenderSink, RenderSsr, view};

impl Repeater {
    pub(super) fn render_stacked_body(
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
            let ((content_html, content_assets), rendered) =
                RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                    crate::sdui::render_with_assets(|s| {
                        item.schema.get(item_ctx).render(item_ctx, s);
                    })
                });
            let actions = self
                .build_item_actions(prepared, ctx, index, key, rendered, plan)
                .named(self.item_label_for(item, &item_ctx));
            let (actions, item_ctx) = (&actions, &item_ctx);
            let kind = ElementKind::REPEATER_ITEM;
            let shell_attrs =
                item_shell_attrs(kind, prepared, key, &actions.item, index, plan, sink);
            sink.render(view! {
                <div ..shell_attrs>
                    {Lazy::new(|s| {
                        self.render_item_header(
                            item,
                            item_ctx,
                            &actions.item,
                            plan,
                            s,
                            Lazy::new(|s| actions.render_order_group(plan, ctx, s)),
                            Lazy::new(|s| {
                                s.render(view! {
                                    <div class={ElementKind::REPEATER_ACTIONS.default_classes()}>
                                        {Lazy::new(|s| actions.render_item_buttons(
                                            plan,
                                            ctx,
                                            item_ctx,
                                            self.custom_item_actions(),
                                            s,
                                        ))}
                                    </div>
                                });
                            }),
                        );
                    })}
                    {Lazy::new(|s| {
                        render_collapsible_body(
                            plan,
                            s,
                            Lazy::new(|s| {
                                s.buf.push_raw(&content_html);
                                s.merge_assets(&content_assets);
                            }),
                        );
                    })}
                </div>
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item_header(
        &self,
        item: &RepeaterItem,
        item_ctx: &ClosureCtx<'_>,
        name: &str,
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
        leading: impl RenderSsr,
        trailing: impl RenderSsr,
    ) {
        let label = self.item_label_for(item, item_ctx);
        let dot = self.item_dot(item_ctx);
        let status = self.item_status_parts(item_ctx);
        sink.render(view! {
            <div class={ElementKind::REPEATER_HEADER.default_classes()}>
                {leading}
                @if let Some(dot) = &dot {
                    <span class="kxed-repeater-dot" style=format!("--kxed-repeater-dot-color:{dot}") aria-hidden="true"></span>
                }
                {label.as_deref().map(|label| view! {
                    <span class={ElementKind::REPEATER_LABEL.default_classes()}>{label}</span>
                })}
                @if let Some((text, color)) = &status {
                    <span class="kxed-repeater-status" style=format!("--kxed-repeater-status-color:{color}")>{text.as_str()}</span>
                }
                {trailing}
                @if plan.collapsible {
                    {Lazy::new(|s| render_toggle_button(name, self.field.size.get(item_ctx), item_ctx, s))}
                }
            </div>
        });
    }

    /// 圆点的颜色，只有过白名单的取值才产出。
    pub(super) fn item_dot(&self, item_ctx: &ClosureCtx<'_>) -> Option<String> {
        let raw = self.item_color.as_ref()?.get(item_ctx);
        css_color(&raw).map(|color| color.to_string())
    }

    /// 状态文字与它的颜色；空串视为没有状态。
    pub(super) fn item_status_parts(&self, item_ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let (text, color) = self.item_status.as_ref()?.get(item_ctx);
        (!text.is_empty()).then(|| (text, color.text_var().to_string()))
    }

    /// 一维数组：item 控件的 store key 就是 `<name>.<index>`，因此构造器直接拿到全名。
    pub(super) fn render_simple_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        keys: &[String],
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(build) = self.simple_item() else {
            return;
        };
        let scope = prepared.name.clone();
        let item_ctx = self.field.lock_items(ctx, ctx.for_scope(&scope));
        for (index, key) in keys.iter().enumerate() {
            let item_name = format!("{}.{index}", prepared.name);
            let item_name_ref = item_name.as_str();
            let action_ctx = self.field.lock_items(ctx, ctx.for_scope(item_name_ref));
            let actions =
                self.build_item_actions(prepared, ctx, index, key, RenderedPaths::default(), plan);
            let kind = ElementKind::REPEATER_SIMPLE_ITEM;
            let shell_attrs =
                item_shell_attrs(kind, prepared, key, &actions.item, index, plan, sink);
            sink.render(view! {
                <div ..shell_attrs>
                    {Lazy::new(|s| build(item_name_ref).render_schema(&item_ctx, s))}
                    {Lazy::new(|s| {
                        actions.render(
                            plan,
                            ElementKind::REPEATER_ACTIONS,
                            ctx,
                            &action_ctx,
                            self.custom_item_actions(),
                            s,
                        );
                    })}
                </div>
            });
        }
    }
}

/// 折叠体只在可折叠时外包容器，不可折叠时直接输出条目内容，不改变外层选择器结构。
fn render_collapsible_body(plan: &ItemPlan, sink: &mut RenderSink<'_>, content: impl RenderSsr) {
    crate::sdui::fields::render_collapsible_collection_body(
        plan.collapsible,
        ElementKind::REPEATER_BODY.default_classes(),
        sink,
        content,
    );
}
