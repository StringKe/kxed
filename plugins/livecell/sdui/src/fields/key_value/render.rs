//! KeyValue 的渲染：表头、行、行内按钮与新增按钮。

use super::{KeyValue, KeyValueEntry, RowPlan};
use crate::schema::{field::FieldChrome, prepared::PreparedField, ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};
use serde_json::{json, Value};

impl KeyValue {
    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let resolved = {
            let ctx = prepared.ctx();
            let entries = self.resolve_entries(&ctx, &prepared.name);
            entries
                .iter()
                .map(|entry| (entry.key.get(&ctx), entry.value.get(&ctx)))
                .collect::<Vec<_>>()
        };
        let state = serde_json::to_string(&resolved).expect("key value state serializes");
        let prepared = prepared.with_state(state);
        let control = {
            let ctx = prepared.ctx();
            let plan = self.row_plan(&ctx, resolved.len());
            let stored = stored_entries(&ctx, &prepared.name);
            let mut control = HtmlDiv::new().class(ElementKind::KEY_VALUE.default_classes());
            if let Some((key, value)) = self.headings(&ctx) {
                control = control.child(headings(&key, &value));
            }
            for (index, (key, value)) in resolved.iter().enumerate() {
                let identity = identity_of(stored, index);
                let entry = (key.as_str(), value.as_str());
                control = control.child(self.row(&prepared, &ctx, entry, index, &identity, &plan));
            }
            control
                .child(
                    HtmlButton::new()
                        .class(ElementKind::KEY_VALUE_ADD.default_classes())
                        .r#type("button")
                        .data("livecell-click", self.add_name(&ctx))
                        .data("livecell-params", encode(&json!([prepared.name.as_str()])))
                        .child(Html::text(&self.add_text(&ctx))),
                )
                .to_html()
        };
        prepared.wrap(control, FieldChrome::Group, None)
    }

    fn resolve_entries(&self, ctx: &ClosureCtx<'_>, name: &str) -> Vec<KeyValueEntry> {
        let declared = self.declared_entries(ctx);
        if !declared.is_empty() {
            return declared;
        }
        stored_entries(ctx, name)
            .iter()
            .map(|item| {
                KeyValueEntry::new(
                    item.get("key").and_then(Value::as_str).unwrap_or_default(),
                    item.get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
            })
            .collect()
    }

    fn row(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        entry: (&str, &str),
        index: usize,
        identity: &str,
        plan: &RowPlan,
    ) -> Html {
        let (key, value) = entry;
        let name = prepared.name.as_str();
        let mut key_input = HtmlInput::new()
            .with_attributes(prepared.control_attributes_for(format!("field:{name}.{index}.key")))
            .r#type("text")
            .name(format!("{name}[{index}][key]"))
            .value(key)
            .placeholder(&plan.key_placeholder);
        if !plan.editable_keys {
            key_input = key_input.readonly();
        }
        let mut row = HtmlDiv::new()
            .class(ElementKind::KEY_VALUE_ROW.default_classes())
            .data("livecell-key", format!("key-value:{name}:{identity}"))
            .child(key_input)
            .child(
                HtmlInput::new()
                    .with_attributes(
                        prepared.control_attributes_for(format!("field:{name}.{index}.value")),
                    )
                    .r#type("text")
                    .name(format!("{name}[{index}][value]"))
                    .value(value)
                    .placeholder(&plan.value_placeholder),
            );
        if plan.reorderable {
            let reorder = self.reorder_name(ctx);
            if index > 0 {
                row = row.child(step(&reorder, "Move up", name, index, key, -1));
            }
            if index + 1 < plan.count {
                row = row.child(step(&reorder, "Move down", name, index, key, 1));
            }
        }
        row.child(delete_button(&self.delete_name(ctx), name, index, key))
            .to_html()
    }
}

/// 表头与行共用同一套列，因此第三格必须存在，否则动作列会把值列挤到表头之外。
fn headings(key: &str, value: &str) -> Html {
    HtmlDiv::new()
        .class(ElementKind::KEY_VALUE_HEAD.default_classes())
        .child(heading(key))
        .child(heading(value))
        .child(heading(""))
        .to_html()
}

fn heading(text: &str) -> HtmlSpan {
    let heading = HtmlSpan::new().class(ElementKind::KEY_VALUE_HEADING.default_classes());
    if text.is_empty() {
        return heading.aria("hidden", "true");
    }
    heading.child(Html::text(text))
}

fn step(action: &str, label: &str, name: &str, index: usize, key: &str, direction: i8) -> Html {
    let params = if action.starts_with("$field.") {
        json!([name, index, direction])
    } else {
        json!([index, key, direction])
    };
    HtmlButton::new()
        .class(ElementKind::KEY_VALUE_REORDER.default_classes())
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text(label))
        .to_html()
}

fn delete_button(action: &str, name: &str, index: usize, key: &str) -> Html {
    let params = if action.starts_with("$field.") {
        json!([name, index])
    } else {
        json!([index, key])
    };
    HtmlButton::new()
        .class(ElementKind::KEY_VALUE_DELETE.default_classes())
        .r#type("button")
        .aria("label", "Remove entry")
        .data("livecell-click", action)
        .data("livecell-params", encode(&params))
        .child(Html::text("Remove"))
        .to_html()
}

fn stored_entries<'a>(ctx: &ClosureCtx<'a>, name: &str) -> &'a [Value] {
    match ctx.get(name) {
        Some(Value::Array(items)) => items.as_slice(),
        _ => &[],
    }
}

fn identity_of(stored: &[Value], index: usize) -> String {
    stored
        .get(index)
        .and_then(|item| item.get("id"))
        .and_then(Value::as_str)
        .map_or_else(|| index.to_string(), str::to_string)
}

fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("key value params serialize")
}
