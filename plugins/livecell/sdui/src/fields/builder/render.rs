//! Builder 的渲染：块外壳、折叠体、只读预览与 block picker。

use super::block::{owned_blocks, stored_blocks};
use super::{BlockPlan, Builder, BuilderBlock, BuilderType};
use crate::schema::{
    field::FieldChrome,
    nested::{register_rendered, RenderedPaths},
    prepared::PreparedField,
    Closure, ClosureCtx, ElementKind,
};
use crate::store::rendered::RenderedCollection;
use crate::{Html, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use serde_json::{json, Map, Value};

impl Builder {
    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let (blocks, rendered) = self.resolve_blocks(&prepared.ctx(), &prepared.name);
        let identities: Vec<(String, String)> = {
            let ctx = prepared.ctx();
            blocks
                .iter()
                .map(|block| (block.key.get(&ctx), block.kind.get(&ctx)))
                .collect()
        };
        let state = serde_json::to_string(&identities).expect("builder identities serialize");
        let prepared = prepared.with_state(state);
        if !self.field.visible.get(&prepared.ctx()) {
            return Html::default();
        }
        if let Some(collection) = rendered {
            register_rendered(context, &prepared.name, collection);
        }
        let control = {
            let ctx = prepared.ctx();
            let mut plan = self.block_plan(&ctx, blocks.len());
            if plan.cloneable && self.add_name(&ctx).starts_with("$field.") {
                plan.clones = RenderedPaths::of(&self.field, context);
            }
            let rendered = blocks
                .iter()
                .zip(&identities)
                .enumerate()
                .map(|(index, (block, identity))| {
                    self.block_html(&prepared, &ctx, block, identity, index, &plan)
                })
                .collect::<Vec<_>>();
            let mut control = HtmlDiv::new()
                .class(ElementKind::BUILDER.default_classes())
                .children(rendered);
            let picker = plan.addable.then(|| self.picker(&prepared, &ctx)).flatten();
            if let Some(picker) = picker {
                control = control.child(picker);
            }
            control.to_html()
        };
        prepared.wrap(control, FieldChrome::Group, None)
    }

    /// store 里已有的数组优先，声明的 blocks 只是 default；第二项是要登记给 runtime 的渲染方式。
    /// 按 key 对上的块沿用声明里的标题、图标与 schema。
    fn resolve_blocks(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
    ) -> (Vec<BuilderBlock>, Option<RenderedCollection>) {
        let declared = self.declared_blocks(ctx);
        if !matches!(ctx.get(name), Some(serde_json::Value::Array(_))) {
            let items = declared.iter().map(
                |block| serde_json::json!({"id": block.key.get(ctx), "kind": block.kind.get(ctx)}),
            );
            let rendered =
                (!declared.is_empty()).then(|| RenderedCollection::Declared(items.collect()));
            return (declared, rendered);
        }
        let blocks = owned_blocks(self.block_types(), ctx, name)
            .into_iter()
            .map(|block| {
                let key = block.key.get(ctx);
                declared
                    .iter()
                    .find(|candidate| candidate.key.get(ctx) == key)
                    .cloned()
                    .unwrap_or(block)
            })
            .collect();
        (blocks, Some(RenderedCollection::View))
    }

    fn block_html(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        block: &BuilderBlock,
        identity: &(String, String),
        index: usize,
        plan: &BlockPlan,
    ) -> Html {
        let (key, kind) = identity;
        let scope = format!("{}.{}", prepared.name, index);
        let block_ctx = ctx.for_scope(&scope);
        let mut shell = HtmlDiv::new()
            .class(ElementKind::BUILDER_BLOCK.default_classes())
            .data("livecell-key", format!("builder:{}:{key}", prepared.name))
            .data("builder-type", kind.as_str());
        if plan.collapsible {
            let open = if plan.collapsed { "false" } else { "true" };
            shell = shell.attr("x-data", format!("{{open:{open}}}"));
        }
        let header = self
            .block_header(block, kind, &block_ctx, plan)
            .child(self.block_actions(prepared, ctx, identity, index, plan));
        shell
            .child(header)
            .child(self.block_body(block, kind, &block_ctx, plan))
            .to_html()
    }

    fn block_header(
        &self,
        block: &BuilderBlock,
        kind: &str,
        block_ctx: &ClosureCtx<'_>,
        plan: &BlockPlan,
    ) -> HtmlDiv {
        let mut header = HtmlDiv::new().class(ElementKind::BUILDER_HEADER.default_classes());
        if plan.collapsible {
            header = header.child(toggle_button());
        }
        if let Some(icon) = self.block_icon(block, kind, block_ctx) {
            header = header.child(
                HtmlSpan::new()
                    .class(ElementKind::BUILDER_ICON.default_classes())
                    .aria("hidden", "true")
                    .child(icon.get(block_ctx)),
            );
        }
        header.child(
            HtmlSpan::new()
                .class(ElementKind::BUILDER_LABEL.default_classes())
                .child(Html::text(&self.block_title(block, kind, block_ctx))),
        )
    }

    /// 预览与表单互斥：只有声明了 preview 的块才换成只读形态。
    fn block_body(
        &self,
        block: &BuilderBlock,
        kind: &str,
        block_ctx: &ClosureCtx<'_>,
        plan: &BlockPlan,
    ) -> Html {
        let content = match (plan.previews, self.block_preview(block, kind, block_ctx)) {
            (true, Some(preview)) => HtmlDiv::new()
                .class(ElementKind::BUILDER_PREVIEW.default_classes())
                .child(preview.get(block_ctx))
                .to_html(),
            _ => block.schema.get(block_ctx).render(block_ctx),
        };
        if !plan.collapsible {
            return content;
        }
        HtmlDiv::new()
            .class(ElementKind::BUILDER_BODY.default_classes())
            .attr("x-show", "open")
            .child(content)
            .to_html()
    }

    fn block_actions(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        identity: &(String, String),
        index: usize,
        plan: &BlockPlan,
    ) -> HtmlDiv {
        let stored = plan
            .clones
            .project(index, stored_blocks(ctx, &prepared.name).get(index));
        let target = BlockTarget {
            name: &prepared.name,
            index,
            key: &identity.0,
            kind: &identity.1,
        };
        let reorder = self.reorder_name(ctx);
        let mut actions = HtmlDiv::new().class(ElementKind::BUILDER_ACTIONS.default_classes());
        if index > 0 {
            actions = actions.child(target.step(&reorder, "Move up", -1));
        }
        if index + 1 < plan.count {
            actions = actions.child(target.step(&reorder, "Move down", 1));
        }
        if plan.cloneable {
            actions = actions.child(target.clone_button(&self.add_name(ctx), stored.as_ref()));
        }
        actions.child(target.step(&self.delete_name(ctx), "Remove", 0))
    }

    /// picker 是一排平铺按钮。图标先于文字，两者共用同一个按钮，因此没有多列排布可言。
    fn picker(&self, prepared: &PreparedField<'_>, ctx: &ClosureCtx<'_>) -> Option<Html> {
        if self.block_types().is_empty() {
            return None;
        }
        let add = self.add_name(ctx);
        let mut types = HtmlDiv::new().class(ElementKind::BUILDER_TYPES.default_classes());
        for block_type in self.block_types() {
            let kind = block_type.name.get(ctx);
            let params = if add.starts_with("$field.") {
                json!([prepared.name.as_str(), kind])
            } else {
                json!([kind])
            };
            let mut button = HtmlButton::new()
                .r#type("button")
                .data("livecell-click", add.as_str())
                .data("livecell-params", encode(&params));
            if let Some(icon) = &block_type.icon {
                button = button.child(
                    HtmlSpan::new()
                        .class(ElementKind::BUILDER_ICON.default_classes())
                        .aria("hidden", "true")
                        .child(icon.get(ctx)),
                );
            }
            types = types.child(button.child(Html::text(&block_type.label.get(ctx))));
        }
        Some(types.to_html())
    }

    /// 标题取第一个非空候选：块级声明 -> Builder 级动态兜底 -> 类型 label -> kind。
    /// 类型 label 排在动态兜底之后，否则一条静态类型名会永远挡住按内容取名。
    fn block_title(&self, block: &BuilderBlock, kind: &str, ctx: &ClosureCtx<'_>) -> String {
        let declared = self
            .declared_type(kind, ctx)
            .map(|block_type| block_type.label.clone());
        let title = [
            block.label.as_ref(),
            self.block_label.as_ref(),
            declared.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|label| label.get(ctx))
        .find(|text| !text.is_empty());
        title.unwrap_or_else(|| kind.to_string())
    }

    fn block_icon(
        &self,
        block: &BuilderBlock,
        kind: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<Closure<Html>> {
        block.icon.clone().or_else(|| {
            self.declared_type(kind, ctx)
                .and_then(|block_type| block_type.icon.clone())
        })
    }

    fn block_preview(
        &self,
        block: &BuilderBlock,
        kind: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<Closure<Html>> {
        block.preview.clone().or_else(|| {
            self.declared_type(kind, ctx)
                .and_then(|block_type| block_type.preview.clone())
        })
    }

    fn declared_type(&self, kind: &str, ctx: &ClosureCtx<'_>) -> Option<&BuilderType> {
        self.block_types()
            .iter()
            .find(|block_type| block_type.name.get(ctx) == kind)
    }
}

fn toggle_button() -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .class(ElementKind::BUILDER_TOGGLE.default_classes())
        .attr("x-on:click", "open=!open")
        .attr(":aria-expanded", "open")
        .aria("label", "Toggle block")
        .child(Html::text("Toggle"))
}

/// 一块的定位信息。`$field.*` 只认路径与下标，自定义动作则需要 key 与 kind 才能自己找回记录。
struct BlockTarget<'a> {
    name: &'a str,
    index: usize,
    key: &'a str,
    kind: &'a str,
}

impl BlockTarget<'_> {
    fn step(&self, action: &str, label: &str, direction: i8) -> HtmlButton {
        let params = if action.starts_with("$field.") {
            json!([self.name, self.index, direction])
        } else {
            json!([self.index, self.key, self.kind, direction])
        };
        button(label, action, &params)
    }

    /// 复制走新增动作：`$field.add` 收到对象会补一个新 `id` 并保留 `kind`，
    /// 因此只需剥掉原 `id`，块类型自然跟着走。
    fn clone_button(&self, action: &str, payload: Option<&Value>) -> HtmlButton {
        let params = if action.starts_with("$field.") {
            json!([self.name, without_identity(payload, self.kind)])
        } else {
            json!([self.index, self.key, self.kind])
        };
        button("Clone", action, &params)
    }
}

fn button(label: &str, action: &str, params: &Value) -> HtmlButton {
    HtmlButton::new()
        .r#type("button")
        .aria("label", label)
        .data("livecell-click", action)
        .data("livecell-params", encode(params))
        .child(Html::text(label))
}

fn without_identity(payload: Option<&Value>, kind: &str) -> Value {
    let mut entries: Map<String, Value> = match payload {
        Some(Value::Object(entries)) => entries
            .iter()
            .filter(|(key, _)| key.as_str() != "id")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        _ => Map::new(),
    };
    entries.insert("kind".to_string(), json!(kind));
    Value::Object(entries)
}

fn encode(params: &Value) -> String {
    serde_json::to_string(params).expect("builder action params serialize")
}
