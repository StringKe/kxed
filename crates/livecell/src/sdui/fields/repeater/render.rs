//! Repeater 的竖排与一维数组渲染。表格骨架在 `table` module，三者共用同一份条目解析。

use super::actions::{add_button, toggle_button, ItemActions};
use super::item::{owned_items, simple_items, stored_items};
use super::{ItemPlan, Repeater, RepeaterItem, RepeaterLayout};
use crate::sdui::schema::{
    field::FieldChrome,
    nested::{register_copies, register_rendered, RenderedPaths},
    prepared::PreparedField,
    ClosureCtx, ElementKind, SchemaComponent,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{Html, HtmlDiv, HtmlSpan, ToHtml};
use serde_json::{json, Value};
use std::collections::HashMap;

impl Repeater {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(ctx);
        let (items, rendered) = self.resolve_items(&prepared.ctx(), &prepared.name);
        let keys: Vec<String> = {
            let ctx = prepared.ctx();
            items.iter().map(|item| item.key.get(&ctx)).collect()
        };
        let prepared = prepared.with_state(keys.join(","));
        if !self.field.visible.get(&prepared.ctx()) {
            prepared.lock();
            return Html::default();
        }
        if let Some(collection) = rendered {
            register_rendered(ctx, &prepared.name, collection);
        }
        let control = {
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
            let body = match layout {
                RepeaterLayout::Table => self.table_body(&prepared, &ctx, &items, &keys, &plan),
                RepeaterLayout::Simple => self.simple_body(&prepared, &ctx, &keys, &plan),
                RepeaterLayout::Stacked => self.stacked_body(&prepared, &ctx, &items, &keys, &plan),
            };
            self.shell(layout, body, &plan, &prepared, &ctx)
        };
        prepared.wrap(control, FieldChrome::Group, None)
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
    fn shell(
        &self,
        layout: RepeaterLayout,
        body: Html,
        plan: &ItemPlan,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        let mut control = HtmlDiv::new().class(ElementKind::REPEATER.default_classes());
        control = match layout {
            RepeaterLayout::Table => {
                let table = control.class(ElementKind::REPEATER_TABLE.default_classes());
                if self.compact {
                    table
                        .class("kxed-repeater-compact-table")
                        .data("density", "compact")
                        .data("kxed-compact-table", "true")
                } else {
                    table
                }
            }
            RepeaterLayout::Simple => control.class(ElementKind::REPEATER_SIMPLE.default_classes()),
            RepeaterLayout::Stacked => control,
        };
        control = control.child(body);
        if plan.addable {
            control = control.child(add_button(
                &self.add_name(ctx),
                &prepared.name,
                plan,
                &self.add_text(ctx),
                layout,
            ));
        }
        control.to_html()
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
    pub(super) fn item_actions<'a>(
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
        }
    }

    fn stacked_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        items: &[RepeaterItem],
        keys: &[String],
        plan: &ItemPlan,
    ) -> Html {
        let rendered = items
            .iter()
            .zip(keys)
            .enumerate()
            .map(|(index, (item, key))| {
                let scope = format!("{}.{}", prepared.name, index);
                let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
                let (content, rendered) =
                    RenderedPaths::record(&item_ctx, &scope, plan.clone_payload, |item_ctx| {
                        item.schema.get(item_ctx).render(item_ctx)
                    });
                let header = self.item_header(item, &item_ctx, plan).child(
                    self.item_actions(prepared, ctx, index, key, rendered, plan)
                        .render(plan, ElementKind::REPEATER_ACTIONS, ctx),
                );
                item_shell(ElementKind::REPEATER_ITEM, prepared, key, plan)
                    .child(header)
                    .child(collapsible_body(content, plan))
                    .to_html()
            })
            .collect::<Vec<_>>();
        Html::fragment(rendered)
    }

    fn item_header(
        &self,
        item: &RepeaterItem,
        item_ctx: &ClosureCtx<'_>,
        plan: &ItemPlan,
    ) -> HtmlDiv {
        let mut header = HtmlDiv::new().class(ElementKind::REPEATER_HEADER.default_classes());
        if plan.collapsible {
            header = header.child(toggle_button(item_ctx));
        }
        if let Some(label) = self.item_label_for(item, item_ctx) {
            header = header.child(
                HtmlSpan::new()
                    .class(ElementKind::REPEATER_LABEL.default_classes())
                    .child(Html::text(&label)),
            );
        }
        header
    }

    /// 一维数组：item 控件的 store key 就是 `<name>.<index>`，因此构造器直接拿到全名。
    fn simple_body(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        keys: &[String],
        plan: &ItemPlan,
    ) -> Html {
        let Some(build) = self.simple_item() else {
            return Html::default();
        };
        let scope = prepared.name.clone();
        let item_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        let rendered = keys
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let item_name = format!("{}.{index}", prepared.name);
                item_shell(ElementKind::REPEATER_SIMPLE_ITEM, prepared, key, plan)
                    .child(build(&item_name).render_schema(&item_ctx))
                    .child(
                        self.item_actions(
                            prepared,
                            ctx,
                            index,
                            key,
                            RenderedPaths::default(),
                            plan,
                        )
                        .render(plan, ElementKind::REPEATER_ACTIONS, ctx),
                    )
                    .to_html()
            })
            .collect::<Vec<_>>();
        Html::fragment(rendered)
    }
}

/// 条目外壳。折叠开关只切 Alpine 局部状态，因此 `x-data` 挂在条目而不是整个字段上。
fn item_shell(
    kind: ElementKind,
    prepared: &PreparedField<'_>,
    key: &str,
    plan: &ItemPlan,
) -> HtmlDiv {
    let shell = HtmlDiv::new()
        .class(kind.default_classes())
        .data("livecell-key", format!("repeater:{}:{key}", prepared.name));
    if !plan.collapsible {
        return shell;
    }
    let open = if plan.collapsed { "false" } else { "true" };
    shell.attr("x-data", format!("{{open:{open}}}"))
}

/// 折叠体只在可折叠时外包容器，不可折叠时直接输出条目内容，不改变外层选择器结构。
fn collapsible_body(content: Html, plan: &ItemPlan) -> Html {
    if !plan.collapsible {
        return content;
    }
    super::ITEM_BODY_TRANSITION
        .into_iter()
        .fold(
            HtmlDiv::new()
                .class(ElementKind::REPEATER_BODY.default_classes())
                .attr("x-show", "open"),
            |body, (name, value)| body.attr(name, value),
        )
        .child(content)
        .to_html()
}
