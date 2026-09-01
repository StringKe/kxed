use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlButton, HtmlDiv, HtmlInput, ToHtml};
use std::sync::Arc;

#[derive(Clone)]
pub struct KeyValueEntry {
    key: Closure<String>,
    value: Closure<String>,
}

impl KeyValueEntry {
    pub fn new(key: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            value: value.into_closure(),
        }
    }
}

pub struct KeyValue {
    pub(super) field: Field,
    entries: Vec<KeyValueEntry>,
    entries_resolver: Option<Arc<dyn Fn(&ClosureCtx<'_>) -> Vec<KeyValueEntry> + Send + Sync>>,
    key_placeholder: Closure<String>,
    value_placeholder: Closure<String>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    add_label: Closure<String>,
}

impl KeyValue {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::KeyValue),
            entries: Vec::new(),
            entries_resolver: None,
            key_placeholder: Closure::value("Key".to_string()),
            value_placeholder: Closure::value("Value".to_string()),
            add_action: None,
            delete_action: None,
            add_label: Closure::value("Add entry".to_string()),
        }
    }

    pub fn entries(mut self, entries: impl IntoIterator<Item = KeyValueEntry>) -> Self {
        self.entries.extend(entries);
        self
    }

    pub fn entries_with(
        mut self,
        entries: impl Fn(&ClosureCtx<'_>) -> Vec<KeyValueEntry> + Send + Sync + 'static,
    ) -> Self {
        self.entries_resolver = Some(Arc::new(entries));
        self
    }

    pub fn key_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.key_placeholder = placeholder.into_closure();
        self
    }

    pub fn value_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.value_placeholder = placeholder.into_closure();
        self
    }

    pub fn add_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.add_action = Some(action.into_closure());
        self
    }

    pub fn delete_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.delete_action = Some(action.into_closure());
        self
    }

    pub fn add_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.add_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let mut entries = self.entries.clone();
        if let Some(resolve) = &self.entries_resolver {
            entries.extend(resolve(&ctx));
        }
        let stored = match ctx.get(&prepared.name) {
            Some(serde_json::Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        if entries.is_empty() {
            entries = stored
                .iter()
                .map(|item| {
                    KeyValueEntry::new(
                        item.get("key")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or(""),
                        item.get("value")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or(""),
                    )
                })
                .collect();
        }
        let resolved: Vec<_> = entries
            .iter()
            .map(|entry| (entry.key.get(&ctx), entry.value.get(&ctx)))
            .collect();
        let state = serde_json::to_string(&resolved).expect("key value state serializes");
        let prepared = prepared.with_state(state);
        let ctx = prepared.ctx();
        let mut rows = Vec::with_capacity(resolved.len());
        for (index, (key, value)) in resolved.iter().enumerate() {
            let identity = stored
                .get(index)
                .and_then(|item| item.get("id").and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| index.to_string());
            let key_target = format!("field:{}.{}.key", prepared.name, index);
            let value_target = format!("field:{}.{}.value", prepared.name, index);
            let mut row = HtmlDiv::new()
                .class(ElementKind::KeyValueRow.default_classes())
                .data(
                    "livewire-key",
                    format!("key-value:{}:{identity}", prepared.name),
                )
                .child(
                    HtmlInput::new()
                        .with_attributes(prepared.control_attributes_for(key_target))
                        .r#type("text")
                        .name(format!("{}[{index}][key]", prepared.name))
                        .value(key)
                        .placeholder(self.key_placeholder.get(&ctx)),
                )
                .child(
                    HtmlInput::new()
                        .with_attributes(prepared.control_attributes_for(value_target))
                        .r#type("text")
                        .name(format!("{}[{index}][value]", prepared.name))
                        .value(value)
                        .placeholder(self.value_placeholder.get(&ctx)),
                );
            let delete = self
                .delete_action
                .as_ref()
                .map(|action| action.get(&ctx))
                .unwrap_or_else(|| crate::FIELD_REMOVE.to_string());
            let params = if delete.starts_with("$field.") {
                serde_json::json!([prepared.name.as_str(), index])
            } else {
                serde_json::json!([index, key])
            };
            row = row.child(
                HtmlButton::new()
                    .class(ElementKind::KeyValueDelete.default_classes())
                    .r#type("button")
                    .aria("label", "Remove entry")
                    .data("livewire-click", delete)
                    .data(
                        "livewire-params",
                        serde_json::to_string(&params).expect("key value delete params serialize"),
                    )
                    .child(Html::text("Remove")),
            );
            rows.push(row.to_html());
        }
        let mut control = HtmlDiv::new()
            .class(ElementKind::KeyValue.default_classes())
            .children(rows);
        control = control.child(
            HtmlButton::new()
                .class(ElementKind::KeyValueAdd.default_classes())
                .r#type("button")
                .data(
                    "livewire-click",
                    self.add_action
                        .as_ref()
                        .map(|action| action.get(&ctx))
                        .unwrap_or_else(|| crate::FIELD_ADD.to_string()),
                )
                .data(
                    "livewire-params",
                    serde_json::to_string(&[prepared.name.as_str()])
                        .expect("key value add params serialize"),
                )
                .child(Html::text(&self.add_label.get(&ctx))),
        );
        prepared.wrap(control.to_html(), FieldChrome::Group, None)
    }
}

field_builders!(KeyValue);
