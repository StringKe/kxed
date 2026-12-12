//! Builder 的渲染：块外壳、折叠体、只读预览与 block picker。

use super::block::owned_blocks;
use super::target::{encode, BlockTarget};
use super::{BlockPlan, Builder, BuilderBlock, BuilderType};
use crate::sdui::schema::{
    field::FieldChrome,
    nested::{register_copies, register_rendered, RenderedPaths},
    prepared::PreparedField,
    Closure, ClosureCtx, ElementKind,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{
    render_with_assets, write_el, AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr,
};
use serde_json::json;
use std::collections::HashMap;

impl Builder {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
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
            prepared.lock();
            return;
        }
        if let Some(collection) = rendered {
            register_rendered(ctx, &prepared.name, collection);
        }
        let (control_html, child_assets) = {
            let ctx = prepared.ctx();
            let paths = ctx.item_paths_of(&prepared.name);
            let ctx = match &paths {
                Some(paths) => ctx.for_items(paths),
                None => ctx,
            };
            let mut plan = self.block_plan(&ctx, blocks.len());
            // 声明值渲染的块在 runtime 物化成 `{"id": key, "kind": kind}`，身份因此就是 key。
            plan.identities = match ctx.get(&prepared.name) {
                Some(serde_json::Value::Array(stored)) => {
                    crate::sdui::store::item_identities(stored)
                }
                _ => identities
                    .iter()
                    .map(|(key, _)| Some(json!({"id": key})))
                    .collect(),
            };
            plan.target = ctx.item_path(&prepared.name);
            let control_attrs = AttrBag::new().class(ElementKind::BUILDER.default_classes());
            render_with_assets(|s| {
                write_el(s, "div", &control_attrs, |s2| {
                    for (index, (block, identity)) in blocks.iter().zip(&identities).enumerate() {
                        self.render_block(&prepared, &ctx, block, identity, index, &plan, s2);
                    }
                    if plan.addable {
                        self.render_picker(&plan, &ctx, s2);
                    }
                });
            })
        };
        for asset in child_assets.items() {
            sink.push_asset(asset.clone());
        }
        prepared.wrap(PreEscaped(control_html), FieldChrome::Group, None, sink);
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
        let mut by_key = HashMap::with_capacity(declared.len());
        for candidate in &declared {
            by_key.entry(candidate.key.get(ctx)).or_insert(candidate);
        }
        let blocks = owned_blocks(self.block_types(), ctx, name)
            .into_iter()
            .map(|block| {
                by_key
                    .get(&block.key.get(ctx))
                    .map_or(block, |declared| (*declared).clone())
            })
            .collect();
        (blocks, Some(RenderedCollection::View))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        block: &BuilderBlock,
        identity: &(String, String),
        index: usize,
        plan: &BlockPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let (key, kind) = identity;
        let scope = format!("{}.{}", prepared.name, index);
        let block_ctx = ctx.for_scope(&scope).locked_if(!plan.interactive);
        let mut shell_attrs = AttrBag::new()
            .class(ElementKind::BUILDER_BLOCK.default_classes())
            .data("livecell-key", format!("builder:{}:{key}", prepared.name))
            .data("builder-type", kind.as_str());
        if plan.collapsible {
            let open = if plan.collapsed { "false" } else { "true" };
            shell_attrs = shell_attrs.attr("x-data", format!("{{open:{open}}}"));
        }
        let ((body_html, body_assets), rendered) =
            RenderedPaths::record(&block_ctx, &scope, plan.clone_payload, |block_ctx| {
                render_with_assets(|s| self.render_block_body(block, kind, block_ctx, plan, s))
            });
        for asset in body_assets.items() {
            sink.push_asset(asset.clone());
        }
        write_el(sink, "div", &shell_attrs, |s| {
            let header_attrs = AttrBag::new().class(ElementKind::BUILDER_HEADER.default_classes());
            write_el(s, "div", &header_attrs, |s2| {
                self.render_block_header_inner(block, kind, &block_ctx, plan, s2);
                self.render_block_actions(prepared, ctx, identity, index, plan, rendered, s2);
            });
            s.buf.push_raw(&body_html);
        });
    }

    fn render_block_header_inner(
        &self,
        block: &BuilderBlock,
        kind: &str,
        block_ctx: &ClosureCtx<'_>,
        plan: &BlockPlan,
        sink: &mut RenderSink<'_>,
    ) {
        if plan.collapsible {
            render_toggle_button(block_ctx, sink);
        }
        if let Some(icon) = self.block_icon(block, kind, block_ctx) {
            let icon_attrs = AttrBag::new()
                .class(ElementKind::BUILDER_ICON.default_classes())
                .aria("hidden", "true");
            let icon_html = icon.get(block_ctx);
            write_el(sink, "span", &icon_attrs, |s| icon_html.render_to(s));
        }
        let label_attrs = AttrBag::new().class(ElementKind::BUILDER_LABEL.default_classes());
        let title = self.block_title(block, kind, block_ctx);
        write_el(sink, "span", &label_attrs, |s| s.buf.push_escaped(&title));
    }

    /// 预览与表单互斥：只有声明了 preview 的块才换成只读形态。
    fn render_block_body(
        &self,
        block: &BuilderBlock,
        kind: &str,
        block_ctx: &ClosureCtx<'_>,
        plan: &BlockPlan,
        sink: &mut RenderSink<'_>,
    ) {
        let render_inner = |s: &mut RenderSink<'_>| match (
            plan.previews,
            self.block_preview(block, kind, block_ctx),
        ) {
            (true, Some(preview)) => {
                let attrs = AttrBag::new().class(ElementKind::BUILDER_PREVIEW.default_classes());
                let preview_html = preview.get(block_ctx);
                write_el(s, "div", &attrs, |s2| preview_html.render_to(s2));
            }
            _ => block.schema.get(block_ctx).render(block_ctx, s),
        };
        if !plan.collapsible {
            render_inner(sink);
            return;
        }
        let body_attrs = crate::sdui::fields::repeater::ITEM_BODY_TRANSITION
            .into_iter()
            .fold(
                AttrBag::new()
                    .class(ElementKind::BUILDER_BODY.default_classes())
                    .attr("x-show", "open"),
                |body, (name, value)| body.attr(name, value),
            );
        write_el(sink, "div", &body_attrs, render_inner);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block_actions(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        identity: &(String, String),
        index: usize,
        plan: &BlockPlan,
        rendered: RenderedPaths,
        sink: &mut RenderSink<'_>,
    ) {
        if plan.clone_payload {
            let mut fields = rendered.fields();
            fields.push("kind".to_string());
            register_copies(ctx, &prepared.name, &identity.0, fields);
        }
        let target = BlockTarget {
            name: &plan.target,
            index,
            key: &identity.0,
            kind: &identity.1,
            identity: plan.identities.get(index).cloned().flatten(),
        };
        let reorder = self.reorder_name(ctx);
        let actions_attrs = AttrBag::new().class(ElementKind::BUILDER_ACTIONS.default_classes());
        write_el(sink, "div", &actions_attrs, |s| {
            if !plan.interactive {
                return;
            }
            if index > 0 {
                target.render_step(&reorder, &ctx.sdui("sdui-move-up"), -1, s);
            }
            if index + 1 < plan.count {
                target.render_step(&reorder, &ctx.sdui("sdui-move-down"), 1, s);
            }
            if plan.cloneable {
                target.render_clone(&self.add_name(ctx), &ctx.sdui("sdui-clone"), s);
            }
            target.render_remove(&self.delete_name(ctx), &ctx.sdui("sdui-remove"), s);
        });
    }

    /// picker 是一排平铺按钮。图标先于文字，两者共用同一个按钮，因此没有多列排布可言。
    fn render_picker(&self, plan: &BlockPlan, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.block_types().is_empty() {
            return;
        }
        let add = self.add_name(ctx);
        let target = &plan.target;
        let types_attrs = AttrBag::new().class(ElementKind::BUILDER_TYPES.default_classes());
        write_el(sink, "div", &types_attrs, |s| {
            for block_type in self.block_types() {
                let kind = block_type.name.get(ctx);
                let params = if add.starts_with("$field.") {
                    json!([target, kind])
                } else {
                    json!([kind])
                };
                let btn_attrs = AttrBag::new()
                    .attr("type", "button")
                    .data("livecell-click", add.as_str())
                    .data("livecell-params", encode(&params));
                let label = block_type.label.get(ctx);
                write_el(s, "button", &btn_attrs, |s2| {
                    if let Some(icon) = &block_type.icon {
                        let icon_attrs = AttrBag::new()
                            .class(ElementKind::BUILDER_ICON.default_classes())
                            .aria("hidden", "true");
                        let icon_html = icon.get(ctx);
                        write_el(s2, "span", &icon_attrs, |s3| icon_html.render_to(s3));
                    }
                    s2.buf.push_escaped(&label);
                });
            }
        });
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
    ) -> Option<Closure<PreEscaped<String>>> {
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
    ) -> Option<Closure<PreEscaped<String>>> {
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

fn render_toggle_button(ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .attr("type", "button")
        .class(ElementKind::BUILDER_TOGGLE.default_classes())
        .attr("x-on:click", "open=!open")
        .attr(":aria-expanded", "open")
        .aria("label", ctx.sdui("sdui-builder-toggle-block"));
    let label = ctx.sdui("sdui-toggle");
    write_el(sink, "button", &attrs, |s| s.buf.push_escaped(&label));
}
