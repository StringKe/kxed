use super::actions::{item_shell_attrs, render_toggle_button};
use super::{ItemPlan, Repeater, RepeaterItem};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, SchemaComponent, nested::RenderedPaths, prepared::PreparedField,
};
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
            let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
            let ((content_html, content_assets), rendered) =
                RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                    crate::sdui::render_with_assets(|s| {
                        item.schema.get(item_ctx).render(item_ctx, s);
                    })
                });
            let actions = self
                .build_item_actions(prepared, ctx, index, key, rendered, plan)
                .named(self.item_label_for(item, &item_ctx));
            let kind = ElementKind::REPEATER_ITEM;
            let shell_attrs =
                item_shell_attrs(kind, prepared, key, &actions.item, index, plan, sink);
            sink.render(view! {
                <div ..shell_attrs>
                    {Lazy::new(|s| {
                        self.render_item_header(
                            item,
                            &item_ctx,
                            &actions.item,
                            plan,
                            s,
                            Lazy::new(|s| {
                                actions.render(
                                    plan,
                                    ElementKind::REPEATER_ACTIONS,
                                    ctx,
                                    &item_ctx,
                                    self.custom_item_actions(),
                                    s,
                                );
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

    fn render_item_header(
        &self,
        item: &RepeaterItem,
        item_ctx: &ClosureCtx<'_>,
        name: &str,
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
        trailing: impl RenderSsr,
    ) {
        let label = self.item_label_for(item, item_ctx);
        sink.render(view! {
            <div class={ElementKind::REPEATER_HEADER.default_classes()}>
                @if plan.collapsible {
                    {Lazy::new(|s| render_toggle_button(name, self.field.size.get(item_ctx), item_ctx, s))}
                }
                {label.as_deref().map(|label| view! {
                    <span class={ElementKind::REPEATER_LABEL.default_classes()}>{label}</span>
                })}
                {trailing}
            </div>
        });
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
        let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        for (index, key) in keys.iter().enumerate() {
            let item_name = format!("{}.{index}", prepared.name);
            let item_name_ref = item_name.as_str();
            let action_ctx = ctx.for_scope(item_name_ref).locked_if(!plan.interactive);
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
