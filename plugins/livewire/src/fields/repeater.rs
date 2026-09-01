use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, Schema, SchemaSource,
};
use crate::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use std::sync::Arc;

#[derive(Clone)]
pub struct RepeaterItem {
    key: Closure<String>,
    label: Option<Closure<String>>,
    schema: SchemaSource,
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

pub struct Repeater {
    pub(super) field: Field,
    items: Vec<RepeaterItem>,
    items_resolver: Option<Arc<dyn Fn(&ClosureCtx<'_>) -> Vec<RepeaterItem> + Send + Sync>>,
    item_schema: SchemaSource,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
    add_label: Closure<String>,
}

impl Repeater {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::Repeater),
            items: Vec::new(),
            items_resolver: None,
            item_schema: Schema::new().into_schema(),
            add_action: None,
            delete_action: None,
            reorder_action: None,
            add_label: Closure::value("Add item".to_string()),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.item_schema = schema.into_schema();
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = RepeaterItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn items_with(
        mut self,
        items: impl Fn(&ClosureCtx<'_>) -> Vec<RepeaterItem> + Send + Sync + 'static,
    ) -> Self {
        self.items_resolver = Some(Arc::new(items));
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

    pub fn reorder_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.reorder_action = Some(action.into_closure());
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
        let mut items = self.items.clone();
        if let Some(resolve) = &self.items_resolver {
            items.extend(resolve(&ctx));
        }
        if items.is_empty() {
            items = owned_items(&self.item_schema, &ctx, &prepared.name);
        }
        let keys: Vec<_> = items.iter().map(|item| item.key.get(&ctx)).collect();
        let prepared = prepared.with_state(keys.join(","));
        let ctx = prepared.ctx();
        let mut rendered = Vec::with_capacity(items.len());
        for (index, (item, key)) in items.iter().zip(keys.iter()).enumerate() {
            let scope = format!("{}.{}", prepared.name, index);
            let item_ctx = ctx.for_scope(&scope);
            let mut header = HtmlDiv::new().class(ElementKind::RepeaterHeader.default_classes());
            if let Some(label) = &item.label {
                header = header.child(HtmlSpan::new().child(Html::text(&label.get(&item_ctx))));
            }
            let mut actions = HtmlDiv::new().class(ElementKind::RepeaterActions.default_classes());
            let reorder = action_name(&self.reorder_action, crate::FIELD_REORDER, &ctx);
            if index > 0 {
                actions = actions.child(item_action(
                    &reorder,
                    "Move up",
                    &prepared.name,
                    index,
                    key,
                    -1,
                ));
            }
            if index + 1 < items.len() {
                actions = actions.child(item_action(
                    &reorder,
                    "Move down",
                    &prepared.name,
                    index,
                    key,
                    1,
                ));
            }
            actions = actions.child(item_action(
                &action_name(&self.delete_action, crate::FIELD_REMOVE, &ctx),
                "Remove",
                &prepared.name,
                index,
                key,
                0,
            ));
            header = header.child(actions);
            rendered.push(
                HtmlDiv::new()
                    .class(ElementKind::RepeaterItem.default_classes())
                    .data("livewire-key", format!("repeater:{}:{key}", prepared.name))
                    .child(header)
                    .child(item.schema.get(&item_ctx).render(&item_ctx))
                    .to_html(),
            );
        }
        let mut control = HtmlDiv::new()
            .class(ElementKind::Repeater.default_classes())
            .children(rendered);
        control = control.child(
            HtmlButton::new()
                .class(ElementKind::RepeaterAdd.default_classes())
                .r#type("button")
                .data(
                    "livewire-click",
                    action_name(&self.add_action, crate::FIELD_ADD, &ctx),
                )
                .data(
                    "livewire-params",
                    serde_json::to_string(&[prepared.name.as_str()])
                        .expect("repeater add params serialize"),
                )
                .child(Html::text(&self.add_label.get(&ctx))),
        );
        prepared.wrap(control.to_html(), FieldChrome::Group, None)
    }
}

fn owned_items(schema: &SchemaSource, ctx: &ClosureCtx<'_>, name: &str) -> Vec<RepeaterItem> {
    let Some(serde_json::Value::Array(items)) = ctx.get(name) else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let key = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .or_else(|| item.get("key").and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| index.to_string());
            RepeaterItem {
                key: Closure::value(key),
                label: item
                    .get("label")
                    .and_then(serde_json::Value::as_str)
                    .map(|label| Closure::value(label.to_string())),
                schema: schema.clone(),
            }
        })
        .collect()
}

fn action_name(action: &Option<Closure<String>>, default: &str, ctx: &ClosureCtx<'_>) -> String {
    action
        .as_ref()
        .map(|action| action.get(ctx))
        .unwrap_or_else(|| default.to_string())
}

fn item_action(
    action: &str,
    label: &str,
    name: &str,
    index: usize,
    key: &str,
    direction: i8,
) -> HtmlButton {
    let params = if action.starts_with("$field.") {
        serde_json::json!([name, index, direction])
    } else {
        serde_json::json!([index, key, direction])
    };
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livewire-click", action)
        .data(
            "livewire-params",
            serde_json::to_string(&params).expect("repeater action params serialize"),
        )
        .child(Html::text(label))
}

field_builders!(Repeater);
