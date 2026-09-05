//! Repeater 的条目、table 模式列定义，以及从 store 数组重建条目。

use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::table::ColumnAlign;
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
/// 列自带 schema 而不是复用 `Repeater::schema`，因为 `Schema` 不暴露子节点，
/// 按位置对齐两份声明会在增删字段时静默错位。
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

    /// 对齐与宽度拼成一条声明串：`HtmlAttributes::attr` 对同名属性是覆盖式写入，
    /// 分开写会互相吃掉。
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

/// 从 store 的对象数组重建条目：`id` 或 `key` 作为 morph 键，缺席时退回下标。
pub(super) fn owned_items(
    schema: &SchemaSource,
    ctx: &ClosureCtx<'_>,
    name: &str,
) -> Vec<RepeaterItem> {
    stored_items(ctx, name)
        .iter()
        .enumerate()
        .map(|(index, item)| RepeaterItem {
            key: Closure::value(item_key(item, index)),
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

fn item_key(item: &Value, index: usize) -> String {
    item.get("id")
        .and_then(Value::as_str)
        .or_else(|| item.get("key").and_then(Value::as_str))
        .map_or_else(|| index.to_string(), str::to_string)
}
