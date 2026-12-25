//! 由表单 schema 派生的只读详情：叫法、选项文字、前后缀与可见条件只在表单声明一次，详情页不再抄一份。

use super::{BooleanEntry, DateEntry, Infolist, InfolistEntry, TextEntry};
use crate::sdui::schema::derived::{FieldSet, plain_fields};
use crate::sdui::schema::field::{DerivedEntryKind, Field};
use crate::sdui::schema::{Closure, ClosureCtx, IntoSchema, SchemaSource};
use crate::sdui::value::cell_text;
use serde_json::Value;
use std::collections::BTreeSet;

/// 一组取自表单的条目，渲染时才按真实上下文展开。
pub(super) struct FormFields {
    schema: SchemaSource,
    names: Vec<String>,
}

impl FormFields {
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    /// 按 `names` 的顺序给出条目。敏感字段与此刻不可见的字段不出条目。
    pub(super) fn entries(&self, ctx: &ClosureCtx<'_>) -> Vec<Box<dyn InfolistEntry>> {
        let mut fields = FieldSet::default();
        fields.source(self.schema.clone());
        let mut visible: Vec<_> = fields
            .entries(ctx)
            .into_iter()
            .filter(|entry| entry.scope.is_empty() && !entry.field.sensitive)
            .filter(|entry| entry.field.visible.get(&entry.field.prepare(ctx).ctx()))
            .collect();
        self.names
            .iter()
            .filter_map(|name| {
                let at = visible.iter().position(|entry| &entry.name == name)?;
                let entry = visible.swap_remove(at);
                Some(derive_entry(entry.name, &entry.field))
            })
            .collect()
    }
}

impl Infolist {
    /// 表单的每个顶层字段延迟到渲染上下文求值，按真实 `viewer` 过滤可见性并按字段类型映射 `BooleanEntry`/`DateEntry`/`TextEntry`，默认 `columns_md(2)`。选项类字段显示选项文字，敏感字段不展示。
    pub fn from_schema(record: Value, schema: impl IntoSchema) -> Self {
        let schema = schema.into_schema();
        let names: Vec<_> = plain_fields(schema.clone())
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        Self::make(record).columns_md(2).form_fields(schema, names)
    }

    /// 从表单里按名字取几个字段作条目，与 `entry` 混排并保持声明顺序。详情页自己分组时用它，叫法与选项文字仍以表单为准。
    /// 敏感字段、此刻不可见的字段和表单里没有的名字不出条目；`options_async` 与 `remote` 的选项不在这里加载，这类字段另写条目显示名称。
    pub fn form_fields(
        self,
        schema: impl IntoSchema,
        names: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let schema = schema.into_schema();
        let sensitive = sensitive_names(&schema);
        let names = names
            .into_iter()
            .map(Into::into)
            .filter(|name| !sensitive.contains(name))
            .collect();
        self.push_form_fields(FormFields { schema, names })
    }
}

/// 记录投影按 `entry_names` 取值，敏感字段的名字留在里面会把明文带进页面状态，因此声明时就去掉。
fn sensitive_names(schema: &SchemaSource) -> BTreeSet<String> {
    let mut fields = FieldSet::default();
    fields.source(schema.clone());
    #[cfg(feature = "fly")]
    fields.include_hidden_containers();
    fields
        .entries(&ClosureCtx::empty())
        .into_iter()
        .filter(|entry| entry.field.sensitive)
        .map(|entry| entry.name)
        .collect()
}

fn derive_entry(name: String, field: &Field) -> Box<dyn InfolistEntry> {
    macro_rules! labelled {
        ($entry:expr) => {{
            let entry = $entry;
            Box::new(match field.label.clone() {
                Some(label) => entry.label(label),
                None => entry,
            }) as Box<dyn InfolistEntry>
        }};
    }
    match (&field.option_labels, field.derived_entry) {
        (Some(labels), _) => {
            let text = option_text(name.clone(), labels.clone());
            labelled!(TextEntry::make(name).format_state_using(text))
        }
        (None, DerivedEntryKind::Boolean) => labelled!(BooleanEntry::make(name)),
        (None, DerivedEntryKind::Date) => labelled!(DateEntry::make(name).date_only()),
        (None, DerivedEntryKind::DateTime) => labelled!(DateEntry::make(name)),
        (None, DerivedEntryKind::Text) => {
            let mut entry = TextEntry::make(name);
            if let Some(prefix) = field.prefix.clone() {
                entry = entry.prefix(prefix);
            }
            if let Some(suffix) = field.suffix.clone() {
                entry = entry.suffix(suffix);
            }
            labelled!(entry)
        }
    }
}

/// 取值换成选项文字，多选逐项换后按 `cell_text` 的写法连接。不在选项里的取值原样显示，存量数据因此不会变成空白。
fn option_text(name: String, labels: Closure<Vec<(String, String)>>) -> Closure<String> {
    Closure::new(move |ctx| {
        let labels = labels.get(&ctx.for_field(&name, None));
        let label = |item: &Value| {
            let text = cell_text(Some(item));
            let boolean = item.as_bool().map(|flag| if flag { "1" } else { "0" });
            let known = labels
                .iter()
                .rev()
                .find(|(value, _)| *value == text || boolean == Some(value.as_str()));
            Value::String(known.map_or(text, |(_, label)| label.clone()))
        };
        match ctx.get(&name) {
            None | Some(Value::Null) => String::new(),
            Some(Value::Array(items)) => {
                cell_text(Some(&Value::Array(items.iter().map(label).collect())))
            }
            Some(item) => cell_text(Some(&label(item))),
        }
    })
}
