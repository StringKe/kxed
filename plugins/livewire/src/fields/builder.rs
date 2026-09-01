use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, Schema, SchemaSource,
};
use crate::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use std::sync::Arc;

#[derive(Clone)]
pub struct BuilderBlock {
    key: Closure<String>,
    kind: Closure<String>,
    label: Closure<String>,
    schema: SchemaSource,
}

impl BuilderBlock {
    pub fn make(key: impl IntoClosure<String>, kind: impl IntoClosure<String>) -> Self {
        Self {
            key: key.into_closure(),
            kind: kind.into_closure(),
            label: Closure::value("Block".to_string()),
            schema: Schema::new().into_schema(),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

#[derive(Clone)]
pub struct BuilderType {
    name: Closure<String>,
    label: Closure<String>,
    schema: SchemaSource,
}

impl BuilderType {
    pub fn new(name: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            label: label.into_closure(),
            schema: Schema::new().into_schema(),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }
}

pub struct Builder {
    pub(super) field: Field,
    blocks: Vec<BuilderBlock>,
    blocks_resolver: Option<Arc<dyn Fn(&ClosureCtx<'_>) -> Vec<BuilderBlock> + Send + Sync>>,
    types: Vec<BuilderType>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
}

impl Builder {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::Builder),
            blocks: Vec::new(),
            blocks_resolver: None,
            types: Vec::new(),
            add_action: None,
            delete_action: None,
            reorder_action: None,
        }
    }

    pub fn blocks(mut self, blocks: impl IntoIterator<Item = BuilderBlock>) -> Self {
        self.blocks.extend(blocks);
        self
    }

    pub fn blocks_with(
        mut self,
        blocks: impl Fn(&ClosureCtx<'_>) -> Vec<BuilderBlock> + Send + Sync + 'static,
    ) -> Self {
        self.blocks_resolver = Some(Arc::new(blocks));
        self
    }

    pub fn types(mut self, types: impl IntoIterator<Item = BuilderType>) -> Self {
        self.types.extend(types);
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        let mut blocks = self.blocks.clone();
        if let Some(resolve) = &self.blocks_resolver {
            blocks.extend(resolve(&ctx));
        }
        if blocks.is_empty() {
            blocks = owned_blocks(&self.types, &ctx, &prepared.name);
        }
        let identities: Vec<_> = blocks
            .iter()
            .map(|block| (block.key.get(&ctx), block.kind.get(&ctx)))
            .collect();
        let prepared = prepared
            .with_state(serde_json::to_string(&identities).expect("builder identities serialize"));
        let ctx = prepared.ctx();
        let mut rendered = Vec::with_capacity(blocks.len());
        for (index, (block, (key, kind))) in blocks.iter().zip(identities.iter()).enumerate() {
            let scope = format!("{}.{}", prepared.name, index);
            let block_ctx = ctx.for_scope(&scope);
            let mut actions = HtmlDiv::new().class(ElementKind::BuilderActions.default_classes());
            let reorder = named_action(&self.reorder_action, crate::FIELD_REORDER, &ctx);
            if index > 0 {
                actions = actions.child(block_action(
                    &reorder,
                    "Move up",
                    &prepared.name,
                    index,
                    key,
                    kind,
                    -1,
                ));
            }
            if index + 1 < blocks.len() {
                actions = actions.child(block_action(
                    &reorder,
                    "Move down",
                    &prepared.name,
                    index,
                    key,
                    kind,
                    1,
                ));
            }
            actions = actions.child(block_action(
                &named_action(&self.delete_action, crate::FIELD_REMOVE, &ctx),
                "Remove",
                &prepared.name,
                index,
                key,
                kind,
                0,
            ));
            rendered.push(
                HtmlDiv::new()
                    .class(ElementKind::BuilderBlock.default_classes())
                    .data("livewire-key", format!("builder:{}:{key}", prepared.name))
                    .data("builder-type", kind)
                    .child(
                        HtmlDiv::new()
                            .class(ElementKind::BuilderHeader.default_classes())
                            .child(HtmlSpan::new().child(Html::text(&block.label.get(&block_ctx))))
                            .child(actions),
                    )
                    .child(block.schema.get(&block_ctx).render(&block_ctx))
                    .to_html(),
            );
        }
        let mut control = HtmlDiv::new()
            .class(ElementKind::Builder.default_classes())
            .children(rendered);
        if !self.types.is_empty() {
            let add = named_action(&self.add_action, crate::FIELD_ADD, &ctx);
            let mut types = HtmlDiv::new().class(ElementKind::BuilderTypes.default_classes());
            for block_type in &self.types {
                let kind = block_type.name.get(&ctx);
                let params = if add.starts_with("$field.") {
                    serde_json::json!([prepared.name.as_str(), kind])
                } else {
                    serde_json::json!([kind])
                };
                types = types.child(
                    HtmlButton::new()
                        .r#type("button")
                        .data("livewire-click", add.as_str())
                        .data(
                            "livewire-params",
                            serde_json::to_string(&params).expect("builder type params serialize"),
                        )
                        .child(Html::text(&block_type.label.get(&ctx))),
                );
            }
            control = control.child(types);
        }
        prepared.wrap(control.to_html(), FieldChrome::Group, None)
    }
}

fn named_action(action: &Option<Closure<String>>, default: &str, ctx: &ClosureCtx<'_>) -> String {
    action
        .as_ref()
        .map(|action| action.get(ctx))
        .unwrap_or_else(|| default.to_string())
}

fn owned_blocks(types: &[BuilderType], ctx: &ClosureCtx<'_>, name: &str) -> Vec<BuilderBlock> {
    let Some(serde_json::Value::Array(items)) = ctx.get(name) else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let kind = item
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            let key = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .or_else(|| item.get("key").and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| index.to_string());
            let schema = types
                .iter()
                .find(|block_type| block_type.name.get(ctx) == kind)
                .map(|block_type| block_type.schema.clone())
                .unwrap_or_else(|| Schema::new().into_schema());
            BuilderBlock {
                key: Closure::value(key),
                kind: Closure::value(kind.clone()),
                label: Closure::value(kind),
                schema,
            }
        })
        .collect()
}

fn block_action(
    action: &str,
    label: &str,
    name: &str,
    index: usize,
    key: &str,
    kind: &str,
    direction: i8,
) -> HtmlButton {
    let params = if action.starts_with("$field.") {
        serde_json::json!([name, index, direction])
    } else {
        serde_json::json!([index, key, kind, direction])
    };
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livewire-click", action)
        .data(
            "livewire-params",
            serde_json::to_string(&params).expect("builder action params serialize"),
        )
        .child(Html::text(label))
}

field_builders!(Builder);
