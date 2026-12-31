//! Repeater 的竖排与一维数组渲染。表格骨架在 `table` module，三者共用同一份条目解析。

use super::actions::{ItemActions, render_add_button};
use super::item::{owned_items, simple_items, stored_items};
use super::{ItemPlan, Repeater, RepeaterItem, RepeaterLayout};
use crate::sdui::schema::{
    ClosureCtx, ElementKind,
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
        let sections = self.section_items && self.layout() == RepeaterLayout::Stacked;
        let leaf = if sections { Leaf::Sections } else { Leaf::Area };
        let prepared = self.field.prepare(ctx).shaped(leaf);
        let hydrated_state = self.hydrated_json_state(&prepared.ctx(), &prepared.name);
        let (items, rendered) = {
            let prepared_ctx = prepared.ctx();
            match &hydrated_state {
                Some((state, parsed_items)) => {
                    let effective = prepared_ctx.with_schema_state(state);
                    let (items, _) = self.resolve_items(&effective, &prepared.name);
                    let rendered = (!parsed_items.is_empty())
                        .then(|| RenderedCollection::Declared(parsed_items.clone()));
                    (items, rendered)
                }
                None => self.resolve_items(&prepared_ctx, &prepared.name),
            }
        };
        let keys: Vec<String> = {
            let prepared_ctx = prepared.ctx();
            match &hydrated_state {
                Some((state, _)) => {
                    let effective = prepared_ctx.with_schema_state(state);
                    items.iter().map(|i| i.key.get(&effective)).collect()
                }
                None => items.iter().map(|i| i.key.get(&prepared_ctx)).collect(),
            }
        };
        let prepared = prepared.with_state(keys.join(","));
        let visible = self.field.visible.get(&prepared.ctx());
        if collecting(ctx) {
            if visible || collecting_hidden(ctx) {
                if let Some((state, _)) = &hydrated_state {
                    let effective_ctx = ctx.with_schema_state(state);
                    let effective_prepared = self.field.prepare(&effective_ctx).shaped(Leaf::Area);
                    self.collect_items(&effective_prepared, &items, sink);
                } else {
                    self.collect_items(&prepared, &items, sink);
                }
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
            let prepared_ctx = prepared.ctx();
            let base_ctx = match &hydrated_state {
                Some((state, _)) => prepared_ctx.with_schema_state(state),
                None => prepared_ctx,
            };
            let paths = base_ctx.item_paths_of(&prepared.name);
            let ctx = match &paths {
                Some(paths) => base_ctx.for_items(paths),
                None => base_ctx,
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
                    RepeaterLayout::Stacked if self.section_items => {
                        self.render_section_body(&prepared, &ctx, &items, &keys, &plan, s);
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
            sections.then_some("kxed-field-sections"),
            sink,
        );
    }

    fn hydrated_json_state(&self, ctx: &ClosureCtx<'_>, name: &str) -> Option<(Value, Vec<Value>)> {
        if !self.json_string {
            return None;
        }
        let Value::String(text) = ctx.get(name)? else {
            return None;
        };
        let trimmed = text.trim();
        let parsed_items = if trimmed.is_empty() {
            Vec::new()
        } else {
            match serde_json::from_str::<Value>(trimmed).ok()? {
                Value::Array(items) => items,
                _ => return None,
            }
        };
        let mut next = match ctx.schema_state() {
            Some(state @ Value::Object(_)) => state.clone(),
            _ => Value::Object(serde_json::Map::new()),
        };
        crate::sdui::schema::dehydrate::set_path(
            &mut next,
            name,
            Value::Array(parsed_items.clone()),
        );
        Some((next, parsed_items))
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
        let mut attrs = prepared
            .labelled(AttrBag::new())
            .class(ElementKind::REPEATER.default_classes())
            .role("group");
        attrs = match layout {
            RepeaterLayout::Table => {
                let table = attrs.class(ElementKind::REPEATER_TABLE.default_classes());
                if self.compact {
                    table
                        .class("kxed-repeater-compact")
                        .data("density", "compact")
                        .data("kxed-compact-table", "true")
                } else {
                    table
                }
            }
            RepeaterLayout::Simple => attrs.class(ElementKind::REPEATER_SIMPLE.default_classes()),
            RepeaterLayout::Stacked if self.section_items => attrs.class("kxed-repeater-sections"),
            RepeaterLayout::Stacked => attrs,
        };
        if plan.draggable() {
            attrs = attrs.data("livecell-reorder", self.reorder_name(ctx));
        }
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
            item: crate::sdui::i18n::count(ctx, "sdui-item-position", index + 1),
        }
    }
}
