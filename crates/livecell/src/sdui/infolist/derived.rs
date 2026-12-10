//! 由表单 schema 派生的只读详情，供详情页与表单字段一一对应的产品省去重复声明。

use super::{BooleanEntry, DateEntry, Infolist, InfolistEntry, TextEntry};
use crate::sdui::schema::derived::{plain_fields, FieldSet};
use crate::sdui::schema::field::DerivedEntryKind;
use crate::sdui::schema::{ClosureCtx, IntoSchema, SchemaSource};
use serde_json::Value;

impl Infolist {
    /// 表单的每个顶层字段延迟到渲染上下文求值，按真实 `viewer` 过滤可见性并按字段类型映射 `BooleanEntry`/`DateEntry`/`TextEntry`，默认 `columns_md(2)`。敏感字段不展示。
    pub fn from_schema(record: Value, schema: impl IntoSchema) -> Self {
        let source = schema.into_schema();
        let names = plain_fields(source.clone())
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        let mut infolist = Self::make(record).columns_md(2);
        infolist.derived_schema = Some(source);
        infolist.derived_entry_names = names;
        infolist
    }
}

pub(super) fn build_entries(
    schema: &SchemaSource,
    ctx: &ClosureCtx<'_>,
) -> Vec<Box<dyn InfolistEntry>> {
    let mut fields = FieldSet::default();
    fields.source(schema.clone());
    fields
        .entries(ctx)
        .into_iter()
        .filter(|entry| entry.scope.is_empty() && !entry.field.sensitive)
        .filter(|entry| entry.field.visible.get(&entry.field.prepare(ctx).ctx()))
        .map(|entry| {
            let label = entry.field.label.clone();
            match entry.field.derived_entry {
                DerivedEntryKind::Boolean => {
                    let item = BooleanEntry::make(entry.name);
                    let item = match label {
                        Some(label) => item.label(label),
                        None => item,
                    };
                    Box::new(item) as Box<dyn InfolistEntry>
                }
                DerivedEntryKind::Date => {
                    let item = DateEntry::make(entry.name).date_only();
                    let item = match label {
                        Some(label) => item.label(label),
                        None => item,
                    };
                    Box::new(item) as Box<dyn InfolistEntry>
                }
                DerivedEntryKind::DateTime => {
                    let item = DateEntry::make(entry.name);
                    let item = match label {
                        Some(label) => item.label(label),
                        None => item,
                    };
                    Box::new(item) as Box<dyn InfolistEntry>
                }
                DerivedEntryKind::Text => {
                    let item = TextEntry::make(entry.name);
                    let item = match label {
                        Some(label) => item.label(label),
                        None => item,
                    };
                    Box::new(item) as Box<dyn InfolistEntry>
                }
            }
        })
        .collect()
}
