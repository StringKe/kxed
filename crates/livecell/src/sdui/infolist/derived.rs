//! 由表单 schema 派生的只读详情，供详情页与表单字段一一对应的产品省去重复声明。

use super::{Infolist, TextEntry};
use crate::sdui::schema::derived::FieldSet;
use crate::sdui::schema::{ClosureCtx, IntoSchema};
use crate::sdui::{RenderOperation, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;

impl Infolist {
    /// 表单的每个顶层字段渲染成一条文本 entry，label 沿用字段声明。敏感字段与按这条记录不可见的字段不展示，Repeater 与 Builder 条目里的子字段跟随容器整体展示。
    pub fn from_schema(record: Value, schema: impl IntoSchema) -> Self {
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false);
        let mut fields = FieldSet::default();
        fields.source(schema.into_schema());
        let entries: Vec<TextEntry> = fields
            .entries(&ctx)
            .into_iter()
            .filter(|entry| entry.scope.is_empty() && !entry.field.sensitive)
            .filter(|entry| entry.field.visible.get(&entry.field.prepare(&ctx).ctx()))
            .map(|entry| {
                let text = TextEntry::make(entry.name.clone());
                match &entry.field.label {
                    Some(label) => text.label(label.clone()),
                    None => text,
                }
            })
            .collect();
        Self::make(record).entries(entries)
    }
}
