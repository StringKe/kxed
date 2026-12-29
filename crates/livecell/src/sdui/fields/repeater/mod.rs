//! Repeater 字段：一组同构子表单。默认竖排，`table` 换成表格骨架按行排一条记录，`simple` 把数据形状从对象数组降成一维数组，item 控件直接挂在数组下标上。

mod actions;
mod item;
mod render;
mod table;
#[cfg(test)]
mod tests;

pub use item::{RepeaterColumn, RepeaterItem};

use actions::{ItemPlan, item_count};

use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode,
    SchemaSource, field::Field, field_api::field_builders, nested::collecting, validation::Rule,
};
use std::sync::Arc;

/// 一维数组模式下单个 item 的构造器：入参是 `<name>.<index>` 这个完整 store key。
/// 一维数组没有子字段名，item 控件的 key 就是数组下标本身，因此名字必须由外面传进来。
type SimpleItem = Arc<dyn Fn(&str) -> SchemaNode + Send + Sync>;

/// Repeater 与 Builder 条目体的折叠过渡，与 Collapse 同档同曲线，展开与收起互为反向；class 在 collection.css。
pub(super) const ITEM_BODY_TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-item-body-enter"),
    ("x-transition:enter-start", "kxed-item-body-hidden"),
    ("x-transition:leave", "kxed-item-body-leave"),
    ("x-transition:leave-end", "kxed-item-body-hidden"),
];

/// 三种排布形态。声明 `simple` 优先于 `table`，因为一维数组没有可拆成列的子字段。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RepeaterLayout {
    Stacked,
    Table,
    Simple,
}

#[derive(Clone)]
pub struct Repeater {
    pub(super) field: Field,
    items: Vec<RepeaterItem>,
    items_resolver: Closure<Vec<RepeaterItem>>,
    item_schema: SchemaSource,
    has_template: bool,
    pub(super) columns: Vec<RepeaterColumn>,
    pub(super) compact: bool,
    simple: Option<SimpleItem>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
    item_actions: Option<SchemaSource>,
    add_label: Closure<String>,
    item_label: Option<Closure<String>>,
    collapsible: Closure<bool>,
    collapsed: Closure<bool>,
    cloneable: Closure<bool>,
    reorderable: Closure<bool>,
    min_items: Option<usize>,
    max_items: Option<Closure<usize>>,
    pub(super) json_string: bool,
}

impl Repeater {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: super::collection_field(name, ElementKind::REPEATER),
            items: Vec::new(),
            items_resolver: Closure::value(Vec::new()),
            item_schema: Schema::new().into_schema(),
            has_template: false,
            columns: Vec::new(),
            compact: false,
            simple: None,
            add_action: None,
            delete_action: None,
            reorder_action: None,
            item_actions: None,
            add_label: crate::sdui::i18n::msg("sdui-repeater-add"),
            item_label: None,
            collapsible: Closure::value(false),
            collapsed: Closure::value(false),
            cloneable: Closure::value(false),
            reorderable: Closure::value(true),
            min_items: None,
            max_items: None,
            json_string: false,
        }
        .with_nested()
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.item_schema = schema.into_schema();
        self.has_template = true;
        self.with_nested()
    }

    pub fn items(mut self, items: impl IntoIterator<Item = RepeaterItem>) -> Self {
        self.items.extend(items);
        self.with_nested()
    }

    pub fn items_with(
        mut self,
        items: impl Fn(&ClosureCtx<'_>) -> Vec<RepeaterItem> + Send + Sync + 'static,
    ) -> Self {
        self.items_resolver = Closure::new(items);
        self.with_nested()
    }

    /// 以 JSON 数组字符串双向读写：水合时自动解析 `Value::String` JSON 数组，提交时序列化回 JSON 数组字符串。
    pub fn json_string(mut self) -> Self {
        self.json_string = true;
        self.with_nested()
    }

    /// 条目来源每变一次就重新登记快照，服务端据此按条目展开子字段的校验与提交面。
    pub(super) fn with_nested(mut self) -> Self {
        if self.json_string {
            self.field.dehydrate.state_using = None;
            let mut plain = self.clone();
            plain.json_string = false;
            let plain = plain.with_nested();
            self.field.dehydrate.state_using =
                Some(Closure::new(move |ctx| dehydrate_json_string(&plain, ctx)));
        }
        let mut snapshot = self.clone();
        snapshot.field.nested = None;
        snapshot.field.template_nested = None;
        let nested_snapshot = snapshot.clone();
        self.field.nested = Some(Arc::new(move |ctx: &ClosureCtx<'_>| {
            let _ = crate::sdui::render_to_string(|sink| {
                nested_snapshot.render_with_context(ctx, sink);
            });
        }));
        self.field.template_nested = Some(Arc::new(move |ctx: &ClosureCtx<'_>| {
            snapshot.collect_template_fields(ctx);
        }));
        self
    }

    /// 换成表格骨架。列自己持有单元格 schema，因为 `Schema` 不暴露子节点，按位置把 `schema()` 的组件对到列上会让两者各自漂移而不报错。
    pub fn table(mut self, columns: impl IntoIterator<Item = RepeaterColumn>) -> Self {
        self.columns.extend(columns);
        self.has_template = true;
        self.with_nested()
    }

    /// 换成一维数组：store 里存的是标量数组而不是对象数组。
    pub fn simple<C>(mut self, item: impl Fn(&str) -> C + Send + Sync + 'static) -> Self
    where
        C: SchemaComponent,
    {
        self.simple = Some(Arc::new(move |name| SchemaNode::component(item(name))));
        self.has_template = true;
        self.with_nested()
    }

    closure_builders! {
        add_action(action: String) => Some;
        delete_action(action: String) => Some;
        reorder_action(action: String) => Some;
    }

    /// 每条 item 操作区内的自定义行内动作，求值上下文为当前条目。
    pub fn item_actions(mut self, actions: impl IntoSchema) -> Self {
        self.item_actions = Some(actions.into_schema());
        self.with_nested()
    }

    pub fn add_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.add_label = label.into_closure();
        self
    }

    /// `add_label` 的同义入口，两者写同一个槽位。
    pub fn add_action_label(self, label: impl IntoClosure<String>) -> Self {
        self.add_label(label)
    }

    /// 每条 item 的标题。闭包在 item 作用域求值，因此能用 `ctx.get("name")` 读本条内容。
    /// 显式声明的 `RepeaterItem::label` 优先于它。
    pub fn item_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.item_label = Some(label.into_closure());
        self
    }

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    /// 初始收起。收起本身蕴含可折叠，否则条目会永远打不开。
    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    pub fn cloneable(self) -> Self {
        self.cloneable_if(true)
    }

    pub fn cloneable_if(mut self, cloneable: impl IntoClosure<bool>) -> Self {
        self.cloneable = cloneable.into_closure();
        self
    }

    /// 关掉排序（拖动与上移下移），默认开启。
    pub fn without_reordering(self) -> Self {
        self.without_reordering_if(true)
    }

    pub fn without_reordering_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.reorderable = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    /// 条数下限。同时挡住删除按钮并注册一条服务端规则，去掉按钮属性也绕不过判定。
    pub fn min_items(mut self, minimum: usize) -> Self {
        self.min_items = Some(minimum);
        self.field
            .rules
            .push(Rule::custom_with_key("min_items", move |value, ctx| {
                if item_count(value) >= minimum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(
                    ctx,
                    "sdui-rule-min-items",
                    minimum,
                ))
            }));
        self
    }

    /// 条数上限，可以是随 schema state 变化的闭包。同时挡住新增按钮并注册一条服务端规则。
    pub fn max_items(mut self, maximum: impl IntoClosure<usize>) -> Self {
        let maximum = maximum.into_closure();
        self.max_items = Some(maximum.clone());
        self.field
            .rules
            .push(Rule::custom_with_key("max_items", move |value, ctx| {
                let maximum = maximum.get(ctx);
                if item_count(value) <= maximum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(
                    ctx,
                    "sdui-rule-max-items",
                    maximum,
                ))
            }));
        self
    }

    pub(super) fn layout(&self) -> RepeaterLayout {
        if self.simple.is_some() {
            RepeaterLayout::Simple
        } else if self.columns.is_empty() {
            RepeaterLayout::Stacked
        } else {
            RepeaterLayout::Table
        }
    }

    pub(super) fn simple_item(&self) -> Option<&SimpleItem> {
        self.simple.as_ref()
    }

    pub(super) fn columns(&self) -> &[RepeaterColumn] {
        &self.columns
    }

    pub(super) fn item_schema(&self) -> &SchemaSource {
        &self.item_schema
    }

    pub(super) fn custom_item_actions(&self) -> Option<&SchemaSource> {
        self.item_actions.as_ref()
    }

    pub(super) fn declared_items(&self, ctx: &ClosureCtx<'_>) -> Vec<RepeaterItem> {
        let mut items = self.items.clone();
        items.extend(self.items_resolver.get(ctx));
        items
    }

    pub(super) fn item_label_for(
        &self,
        item: &RepeaterItem,
        ctx: &ClosureCtx<'_>,
    ) -> Option<String> {
        item.label
            .as_ref()
            .or(self.item_label.as_ref())
            .map(|label| label.get(ctx))
            .filter(|text| !text.is_empty())
    }

    pub(super) fn add_name(&self, ctx: &ClosureCtx<'_>) -> String {
        actions::action_name(&self.add_action, crate::sdui::FIELD_ADD, ctx)
    }

    pub(super) fn delete_name(&self, ctx: &ClosureCtx<'_>) -> String {
        actions::action_name(&self.delete_action, crate::sdui::FIELD_REMOVE, ctx)
    }

    pub(super) fn reorder_name(&self, ctx: &ClosureCtx<'_>) -> String {
        actions::action_name(&self.reorder_action, crate::sdui::FIELD_REORDER, ctx)
    }

    pub(super) fn add_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.add_label.get(ctx)
    }

    fn plan(&self, ctx: &ClosureCtx<'_>, count: usize) -> ItemPlan {
        let simple = self.layout() == RepeaterLayout::Simple;
        let interactive = self.field.is_interactive(ctx);
        // 一维数组的 clone 会把标量当 block kind 推进 store，因此只在对象数组下开放。
        let cloneable = interactive && !simple && self.cloneable.get(ctx);
        ItemPlan {
            count,
            interactive,
            reorderable: interactive && self.reorderable.get(ctx),
            deletable: interactive && count > self.min_items.unwrap_or(0),
            cloneable,
            addable: interactive && self.addable_shape(ctx, count),
            collapsible: self.collapsible.get(ctx),
            collapsed: self.collapsed.get(ctx),
            clone_payload: cloneable
                && !collecting(ctx)
                && self.add_name(ctx).starts_with("$field."),
            identities: Vec::new(),
            target: String::new(),
        }
    }
}

field_builders!(Repeater);

fn dehydrate_json_string(plain: &Repeater, ctx: &ClosureCtx<'_>) -> serde_json::Value {
    use serde_json::{Map, Value};

    let raw = ctx.get(ctx.name());
    let items = match raw {
        None | Some(Value::Null) => return Value::String("[]".to_string()),
        Some(Value::Array(items)) => items.clone(),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Value::String("[]".to_string());
            }
            match serde_json::from_str::<Value>(trimmed) {
                Ok(Value::Array(items)) => items,
                _ => return Value::String(text.clone()),
            }
        }
        Some(other) => return other.clone(),
    };
    if items.is_empty() {
        return Value::String("[]".to_string());
    }
    let has_children = plain.has_template || !plain.columns.is_empty() || !plain.items.is_empty();
    let final_items = if has_children {
        let plain_name = plain.field.name.get(ctx);
        let mut temp_map = Map::new();
        temp_map.insert(plain_name.clone(), Value::Array(items));
        let temp_store = Value::Object(temp_map);
        let anonymous = crate::sdui::Viewer::anonymous();
        let viewer = ctx.viewer().unwrap_or(&anonymous);
        let dehydrated = crate::sdui::Dehydrator::from_schema(
            Schema::new().component(plain.clone()),
        )
        .apply_as(&temp_store, viewer, ctx.operation());
        dehydrated
            .get(&plain_name)
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()))
    } else {
        Value::Array(items)
    };
    Value::String(serde_json::to_string(&final_items).expect("repeater json array serializes"))
}
