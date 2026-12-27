//! Repeater 的竖排与一维数组渲染。表格骨架在 `table` module，三者共用同一份条目解析。

use super::actions::{ItemActions, render_add_button, render_toggle_button};
use super::item::{owned_items, simple_items, stored_items};
use super::{ItemPlan, Repeater, RepeaterItem, RepeaterLayout};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, SchemaComponent,
    field::FieldChrome,
    nested::{RenderedPaths, collecting, collecting_hidden, register_copies, register_rendered},
    prepared::PreparedField,
    shape::Leaf,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};
use serde_json::{Value, json};
use std::collections::HashMap;

impl Repeater {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx).shaped(Leaf::Area);
        let (items, rendered) = self.resolve_items(&prepared.ctx(), &prepared.name);
        let keys: Vec<String> = items.iter().map(|i| i.key.get(&prepared.ctx())).collect();
        let prepared = prepared.with_state(keys.join(","));
        let visible = self.field.visible.get(&prepared.ctx());
        if collecting(ctx) {
            if visible || collecting_hidden(ctx) {
                self.collect_items(&prepared, &items, sink);
            }
            return;
        }
        if !visible {
            prepared.lock();
            return;
        }
        if let Some(collection) = rendered {
            register_rendered(ctx, &prepared.name, collection);
        }
        let (control_html, control_assets) = crate::sdui::render_with_assets(|s| {
            let ctx = prepared.ctx();
            let paths = ctx.item_paths_of(&prepared.name);
            let ctx = match &paths {
                Some(paths) => ctx.for_items(paths),
                None => ctx,
            };
            let mut plan = self.plan(&ctx, items.len());
            plan.identities = self.identities(&ctx, &prepared.name, &keys);
            plan.target = ctx.item_path(&prepared.name);
            let layout = self.layout();
            self.render_shell(
                layout,
                &plan,
                &prepared,
                &ctx,
                s,
                Lazy::new(|s| match layout {
                    RepeaterLayout::Table => {
                        self.render_table_body(&prepared, &ctx, &items, &keys, &plan, s);
                    }
                    RepeaterLayout::Simple => {
                        self.render_simple_body(&prepared, &ctx, &keys, &plan, s);
                    }
                    RepeaterLayout::Stacked => {
                        self.render_stacked_body(&prepared, &ctx, &items, &keys, &plan, s);
                    }
                }),
            );
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }

    /// store 里已有的数组优先，声明的 items 只是 default；第二项是要登记给 runtime 的渲染方式。
    /// 按 key 对上的条目沿用声明里的 schema 与标题，声明值被物化进 store 之后这些条目因此不变形。
    fn resolve_items(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
    ) -> (Vec<RepeaterItem>, Option<RenderedCollection>) {
        let declared = self.declared_items(ctx);
        let simple = self.layout() == RepeaterLayout::Simple;
        if !matches!(ctx.get(name), Some(Value::Array(_))) {
            let items = declared.iter().map(|item| {
                if simple {
                    Value::Null
                } else {
                    json!({"id": item.key.get(ctx)})
                }
            });
            let rendered =
                (!declared.is_empty()).then(|| RenderedCollection::Declared(items.collect()));
            return (declared, rendered);
        }
        let owned = if simple {
            simple_items(ctx, name)
        } else {
            owned_items(self.item_schema(), ctx, name)
        };
        let mut by_key = HashMap::with_capacity(declared.len());
        for candidate in &declared {
            by_key.entry(candidate.key.get(ctx)).or_insert(candidate);
        }
        let items = owned
            .into_iter()
            .map(|item| {
                by_key
                    .get(&item.key.get(ctx))
                    .map_or(item, |declared| (*declared).clone())
            })
            .collect();
        (items, Some(RenderedCollection::View))
    }

    /// 外壳与新增按钮三种形态共用：`max_items` 到顶时新增按钮整个不渲染。
    fn render_shell(
        &self,
        layout: RepeaterLayout,
        plan: &ItemPlan,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
        body: impl RenderSsr,
    ) {
        let mut attrs = AttrBag::new().class(ElementKind::REPEATER.default_classes());
        attrs = match layout {
            RepeaterLayout::Table => {
                let table = attrs.class(ElementKind::REPEATER_TABLE.default_classes());
                if self.compact {
                    table
                        .class("kxed-repeater-compact-table")
                        .data("density", "compact")
                        .data("kxed-compact-table", "true")
                } else {
                    table
                }
            }
            RepeaterLayout::Simple => attrs.class(ElementKind::REPEATER_SIMPLE.default_classes()),
            RepeaterLayout::Stacked => attrs,
        };
        sink.render(view! {
            <div ..attrs>
                {body}
                @if plan.addable {
                    {Lazy::new(|s| {
                        render_add_button(
                            &self.add_name(ctx),
                            &prepared.name,
                            plan,
                            &self.add_text(ctx),
                            layout,
                            self.field.size.get(ctx),
                            s,
                        );
                    })}
                }
            </div>
        });
    }

    /// 已在合并视图里的条目按 `store::item_identities` 取身份；声明值渲染的条目在 runtime 物化成 `{"id": key}`，身份就是 key。
    /// 一维数组的条目是标量，没有身份，按钮只带位置。
    fn identities(&self, ctx: &ClosureCtx<'_>, name: &str, keys: &[String]) -> Vec<Option<Value>> {
        let stored = stored_items(ctx, name);
        if matches!(ctx.get(name), Some(Value::Array(_))) {
            return crate::sdui::store::item_identities(stored);
        }
        let declared = self.layout() != RepeaterLayout::Simple;
        keys.iter()
            .map(|key| declared.then(|| json!({"id": key})))
            .collect()
    }

    /// 可复制的条目把渲染过的字段登记给 runtime，`$field.duplicate` 只复制这些字段。
    pub(super) fn build_item_actions<'a>(
        &self,
        prepared: &'a PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        index: usize,
        key: &'a str,
        rendered: RenderedPaths,
        plan: &'a ItemPlan,
    ) -> ItemActions<'a> {
        if plan.clone_payload {
            register_copies(ctx, &prepared.name, key, rendered.fields());
        }
        let identity = plan.identities.get(index).cloned().flatten();
        ItemActions {
            reorder: self.reorder_name(ctx),
            delete: self.delete_name(ctx),
            add: self.add_name(ctx),
            name: &plan.target,
            index,
            key,
            identity,
            size: self.field.size.get(ctx),
        }
    }

    fn render_stacked_body(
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
            let shell_attrs = item_shell_attrs(ElementKind::REPEATER_ITEM, prepared, key, plan);
            let actions = self.build_item_actions(prepared, ctx, index, key, rendered, plan);
            sink.render(view! {
                <div ..shell_attrs>
                    {Lazy::new(|s| {
                        self.render_item_header(
                            item,
                            &item_ctx,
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
        plan: &ItemPlan,
        sink: &mut RenderSink<'_>,
        trailing: impl RenderSsr,
    ) {
        let label = self.item_label_for(item, item_ctx);
        sink.render(view! {
            <div class={ElementKind::REPEATER_HEADER.default_classes()}>
                @if plan.collapsible {
                    {Lazy::new(|s| render_toggle_button(self.field.size.get(item_ctx), item_ctx, s))}
                }
                {label.as_deref().map(|label| view! {
                    <span class={ElementKind::REPEATER_LABEL.default_classes()}>{label}</span>
                })}
                {trailing}
            </div>
        });
    }

    /// 一维数组：item 控件的 store key 就是 `<name>.<index>`，因此构造器直接拿到全名。
    fn render_simple_body(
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
            let shell_attrs =
                item_shell_attrs(ElementKind::REPEATER_SIMPLE_ITEM, prepared, key, plan);
            let actions =
                self.build_item_actions(prepared, ctx, index, key, RenderedPaths::default(), plan);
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

/// 条目外壳。折叠开关只切 Alpine 局部状态，因此 `x-data` 挂在条目而不是整个字段上。
fn item_shell_attrs(
    kind: ElementKind,
    prepared: &PreparedField<'_>,
    key: &str,
    plan: &ItemPlan,
) -> AttrBag {
    let shell = AttrBag::new()
        .class(kind.default_classes())
        .data("livecell-key", format!("repeater:{}:{key}", prepared.name));
    if !plan.collapsible {
        return shell;
    }
    let open = if plan.collapsed { "false" } else { "true" };
    shell.attr("x-data", format!("{{open:{open}}}"))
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
