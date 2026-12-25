//! Repeater 的条目、table 模式列定义，以及从 store 数组重建条目。

use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::sdui::table::ColumnAlign;
use serde_json::Value;

#[derive(Clone)]
pub struct RepeaterItem {
    pub(super) key: Closure<String>,
    pub(super) label: Option<Closure<String>>,
    pub(super) schema: SchemaSource,
}

impl RepeaterItem {
    pub fn make(key: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            label: None,
            schema: Schema::new().into_schema(),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

/// table 模式的一列：表头文字加单元格里的 schema。
/// 列自带 schema 而不是复用 `Repeater::schema`，因为 `Schema` 不暴露子节点，按位置对齐两份声明会在增删字段时静默错位。
#[derive(Clone)]
pub struct RepeaterColumn {
    pub(super) label: Closure<String>,
    pub(super) schema: SchemaSource,
    align: ColumnAlign,
    width: Option<u16>,
    required: bool,
}

impl RepeaterColumn {
    pub fn new(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            schema: Schema::new().into_schema(),
            align: ColumnAlign::Start,
            width: None,
            required: false,
        }
    }

    pub fn component(mut self, component: impl SchemaComponent) -> Self {
        self.schema = Schema::new().component(component).into_schema();
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn align(mut self, align: ColumnAlign) -> Self {
        self.align = align;
        self
    }

    /// 列宽只收百分比整数：任意字符串写进 inline style 等于把样式注入面开出来。
    pub fn width_percent(mut self, percent: u16) -> Self {
        self.width = Some(percent.min(100));
        self
    }

    /// 只给表头加星号。单元格里的字段自己声明 required，两者互不影响。
    pub fn mark_as_required(mut self) -> Self {
        self.required = true;
        self
    }

    pub(super) fn is_required(&self) -> bool {
        self.required
    }

    pub(super) fn cell_style(&self) -> Option<&'static str> {
        self.align.style()
    }

    /// 对齐与宽度拼成一条声明串：`AttrBag::attr` 对同名属性是覆盖式写入，分开写会互相吃掉。
    pub(super) fn header_style(&self) -> Option<String> {
        let mut declarations: Vec<String> = Vec::new();
        if let Some(align) = self.align.style() {
            declarations.push(align.to_string());
        }
        if let Some(width) = self.width {
            declarations.push(format!("width:{width}%"));
        }
        (!declarations.is_empty()).then(|| declarations.join(";"))
    }
}

/// 从 store 的对象数组重建条目：morph 键取 `store::item_keys`，与按钮身份和复制登记同一个值。
pub(super) fn owned_items(
    schema: &SchemaSource,
    ctx: &ClosureCtx<'_>,
    name: &str,
) -> Vec<RepeaterItem> {
    let items = stored_items(ctx, name);
    items
        .iter()
        .zip(crate::sdui::store::item_keys(items))
        .map(|(item, key)| RepeaterItem {
            key: Closure::value(key),
            label: item
                .get("label")
                .and_then(Value::as_str)
                .map(|label| Closure::value(label.to_string())),
            schema: schema.clone(),
        })
        .collect()
}

/// 一维数组没有 `id` 可用，下标就是键：数组元素是标量，重排后键跟着位置走。
pub(super) fn simple_items(ctx: &ClosureCtx<'_>, name: &str) -> Vec<RepeaterItem> {
    (0..stored_items(ctx, name).len())
        .map(|index| RepeaterItem::make(index.to_string()))
        .collect()
}

pub(super) fn stored_items<'a>(ctx: &ClosureCtx<'a>, name: &str) -> &'a [Value] {
    match ctx.get(name) {
        Some(Value::Array(items)) => items.as_slice(),
        _ => &[],
    }
}

#[cfg(feature = "fly")]
impl super::Repeater {
    /// 按模板作用域 `<name>.*` 渲染一次虚拟行，供 `Select::options_async` 在空表单时也能收集行内字段。
    pub(super) fn collect_template_fields(&self, ctx: &ClosureCtx<'_>) {
        let prepared = self.field.prepare(ctx);
        let scope = format!("{}.*", prepared.name);
        let item_ctx = ctx.for_scope(&scope);
        let _ = crate::sdui::render_to_string(|sink| match self.layout() {
            super::RepeaterLayout::Simple => {
                if let Some(build) = self.simple_item() {
                    let scope_ctx = ctx.for_scope(&prepared.name);
                    build(&scope).render_schema(&scope_ctx, sink);
                }
            }
            super::RepeaterLayout::Table => {
                for column in &self.columns {
                    column.schema.get(&item_ctx).render(&item_ctx, sink);
                }
            }
            super::RepeaterLayout::Stacked => {
                self.item_schema().get(&item_ctx).render(&item_ctx, sink);
                for item in &self.items {
                    item.schema.get(&item_ctx).render(&item_ctx, sink);
                }
            }
        });
    }
}

impl super::Repeater {
    pub(super) fn collect_items(
        &self,
        prepared: &crate::sdui::schema::PreparedField<'_>,
        items: &[RepeaterItem],
        sink: &mut crate::sdui::RenderSink<'_>,
    ) {
        let ctx = prepared.ctx();
        let locked = !self.field.is_interactive(&ctx);
        match self.layout() {
            super::RepeaterLayout::Simple => {
                let Some(build) = self.simple_item() else {
                    return;
                };
                let scope_ctx = ctx.for_scope(&prepared.name).locked_if(locked);
                for index in 0..items.len() {
                    let name = format!("{}.{index}", prepared.name);
                    build(&name).render_schema(&scope_ctx, sink);
                }
            }
            super::RepeaterLayout::Table => {
                for index in 0..items.len() {
                    let scope = format!("{}.{index}", prepared.name);
                    let item_ctx = ctx.for_scope(&scope).locked_if(locked);
                    for column in &self.columns {
                        column.schema.get(&item_ctx).render(&item_ctx, sink);
                    }
                }
            }
            super::RepeaterLayout::Stacked => {
                for (index, item) in items.iter().enumerate() {
                    let scope = format!("{}.{index}", prepared.name);
                    let item_ctx = ctx.for_scope(&scope).locked_if(locked);
                    item.schema.get(&item_ctx).render(&item_ctx, sink);
                }
            }
        }
    }
}
