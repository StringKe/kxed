//! Builder 的块与块类型，以及从 store 的 `kind` 字段按类型重建块。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaSource};
use crate::sdui::PreEscaped;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone)]
pub struct BuilderBlock {
    pub(super) key: Closure<String>,
    pub(super) kind: Closure<String>,
    pub(super) label: Option<Closure<String>>,
    pub(super) icon: Option<Closure<PreEscaped<String>>>,
    pub(super) preview: Option<Closure<PreEscaped<String>>>,
    pub(super) schema: SchemaSource,
}

impl BuilderBlock {
    pub fn make(key: impl IntoClosure<String>, kind: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            kind: kind.into_closure(),
            label: None,
            icon: None,
            preview: None,
            schema: Schema::new().into_schema(),
        }
    }

    /// 块标题。闭包在块作用域求值，因此能读本块内容取名。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 只读预览。`Builder::block_previews` 打开后用它替换表单。
    pub fn preview(mut self, preview: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.preview = Some(preview.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

#[derive(Clone)]
pub struct BuilderType {
    pub(super) name: Closure<String>,
    pub(super) label: Closure<String>,
    pub(super) icon: Option<Closure<PreEscaped<String>>>,
    pub(super) preview: Option<Closure<PreEscaped<String>>>,
    pub(super) schema: SchemaSource,
}

impl BuilderType {
    pub fn new(name: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            label: label.into_closure(),
            icon: None,
            preview: None,
            schema: Schema::new().into_schema(),
        }
    }

    /// 图标同时出现在 block picker 按钮与该类型每个块的标题栏上。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 该类型的只读预览。闭包在块作用域求值，因此能读本块内容。
    pub fn preview(mut self, preview: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.preview = Some(preview.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

/// 按 store 里的 `kind` 找回类型声明的 schema。label、icon 与 preview 留空，渲染时再按 kind 回到 `BuilderType` 上取，因此块级声明始终优先于类型默认值。
pub(super) fn owned_blocks(
    types: &[BuilderType],
    ctx: &ClosureCtx<'_>,
    name: &str,
) -> Vec<BuilderBlock> {
    let Some(Value::Array(items)) = ctx.get(name) else {
        return Vec::new();
    };
    let mut by_name = HashMap::with_capacity(types.len());
    for block in types {
        by_name.entry(block.name.get(ctx)).or_insert(block);
    }
    items
        .iter()
        .zip(crate::sdui::store::item_keys(items))
        .map(|(item, key)| {
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let declared = by_name.get(&kind);
            BuilderBlock {
                key: Closure::value(key),
                kind: Closure::value(kind),
                label: None,
                icon: None,
                preview: None,
                schema: declared
                    .map_or_else(|| Schema::new().into_schema(), |block| block.schema.clone()),
            }
        })
        .collect()
}
