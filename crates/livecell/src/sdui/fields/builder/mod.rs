//! Builder 字段：一串带类型的内容块。block 的类型由 `BuilderType` 声明，store 里每条记录带 `kind`，因此换进程重挂后仍能按类型重建同一棵子表单。

mod block;
mod render;
mod target;
#[cfg(test)]
mod tests;

pub use block::{BuilderBlock, BuilderType};

use crate::sdui::schema::{
    field::Field, field_api::field_builders, nested::collecting, validation::Rule, Closure,
    ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::Html;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct Builder {
    pub(super) field: Field,
    blocks: Vec<BuilderBlock>,
    blocks_resolver: Closure<Vec<BuilderBlock>>,
    types: Vec<BuilderType>,
    add_action: Option<Closure<String>>,
    delete_action: Option<Closure<String>>,
    reorder_action: Option<Closure<String>>,
    pub(super) block_label: Option<Closure<String>>,
    collapsible: Closure<bool>,
    collapsed: Closure<bool>,
    cloneable: Closure<bool>,
    previews: Closure<bool>,
    max_items: Option<usize>,
}

impl Builder {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::BUILDER),
            blocks: Vec::new(),
            blocks_resolver: Closure::value(Vec::new()),
            types: Vec::new(),
            add_action: None,
            delete_action: None,
            reorder_action: None,
            block_label: None,
            collapsible: Closure::value(false),
            collapsed: Closure::value(false),
            cloneable: Closure::value(false),
            previews: Closure::value(false),
            max_items: None,
        }
        .with_nested()
    }

    pub fn blocks(mut self, blocks: impl IntoIterator<Item = BuilderBlock>) -> Self {
        self.blocks.extend(blocks);
        self.with_nested()
    }

    pub fn blocks_with(
        mut self,
        blocks: impl Fn(&ClosureCtx<'_>) -> Vec<BuilderBlock> + Send + Sync + 'static,
    ) -> Self {
        self.blocks_resolver = Closure::new(blocks);
        self.with_nested()
    }

    pub fn types(mut self, types: impl IntoIterator<Item = BuilderType>) -> Self {
        self.types.extend(types);
        self.with_nested()
    }

    /// 块来源每变一次就重新登记快照，服务端据此按块展开子字段的校验与提交面。
    fn with_nested(mut self) -> Self {
        let mut snapshot = self.clone();
        snapshot.field.nested = None;
        self.field.nested = Some(Arc::new(move |ctx: &ClosureCtx<'_>| {
            snapshot.render_with_context(ctx);
        }));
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

    /// 所有 block 的标题兜底。闭包在 block 作用域求值，因此能按块内容取名。
    /// 优先级低于 `BuilderBlock::label`，高于 `BuilderType::label`。
    pub fn block_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.block_label = Some(label.into_closure());
        self
    }

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    /// 初始收起。收起本身蕴含可折叠，否则块会永远打不开。
    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    pub fn cloneable(self) -> Self {
        self.cloneable_if(true)
    }

    pub fn cloneable_if(mut self, cloneable: impl IntoClosure<bool>) -> Self {
        self.cloneable = cloneable.into_closure();
        self
    }

    /// 把已有 block 渲染成只读预览而不是表单。没有声明 `preview` 的类型仍渲染为表单，否则一个类型漏写预览就会在页面上留下一块空白。
    pub fn block_previews(self) -> Self {
        self.block_previews_if(true)
    }

    pub fn block_previews_if(mut self, previews: impl IntoClosure<bool>) -> Self {
        self.previews = previews.into_closure();
        self
    }

    /// 块数上限。同时收起 block picker 并注册一条服务端规则。
    pub fn max_items(mut self, maximum: usize) -> Self {
        self.max_items = Some(maximum);
        self.field
            .rules
            .push(Rule::custom_with_key("max_items", move |value, ctx| {
                if value.and_then(Value::as_array).map_or(0, Vec::len) <= maximum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(
                    ctx,
                    "sdui-rule-max-blocks",
                    maximum,
                ))
            }));
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(super) fn block_types(&self) -> &[BuilderType] {
        &self.types
    }

    pub(super) fn declared_blocks(&self, ctx: &ClosureCtx<'_>) -> Vec<BuilderBlock> {
        let mut blocks = self.blocks.clone();
        blocks.extend(self.blocks_resolver.get(ctx));
        blocks
    }

    pub(super) fn block_plan(&self, ctx: &ClosureCtx<'_>, count: usize) -> BlockPlan {
        let interactive = self.field.is_interactive(ctx);
        let cloneable = interactive && self.cloneable.get(ctx);
        BlockPlan {
            count,
            interactive,
            cloneable,
            addable: interactive && self.max_items.is_none_or(|maximum| count < maximum),
            collapsible: self.collapsible.get(ctx),
            collapsed: self.collapsed.get(ctx),
            previews: !collecting(ctx) && self.previews.get(ctx),
            clone_payload: cloneable
                && !collecting(ctx)
                && self.add_name(ctx).starts_with("$field."),
            identities: Vec::new(),
            target: String::new(),
        }
    }

    pub(super) fn add_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.add_action, crate::sdui::FIELD_ADD, ctx)
    }

    pub(super) fn delete_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.delete_action, crate::sdui::FIELD_REMOVE, ctx)
    }

    pub(super) fn reorder_name(&self, ctx: &ClosureCtx<'_>) -> String {
        resolve(&self.reorder_action, crate::sdui::FIELD_REORDER, ctx)
    }
}

/// 一次渲染里每块能出现哪些按钮，以及块体是表单还是预览。
pub(super) struct BlockPlan {
    pub count: usize,
    /// 字段禁用或只读时为假：不出排序、复制、删除与 block picker，块里的子字段按禁用渲染。
    pub interactive: bool,
    pub cloneable: bool,
    pub addable: bool,
    pub collapsible: bool,
    pub collapsed: bool,
    pub previews: bool,
    /// 复制交给 `$field.duplicate` 时，块体渲染要顺带记下页面可见的字段路径登记给 runtime。
    pub clone_payload: bool,
    /// 每块随集合按钮发出的身份，按渲染下标排列。
    pub identities: Vec<Option<serde_json::Value>>,
    /// `ClosureCtx::item_path` 换算后的集合目标，整组块按钮与 picker 共用，只进 `$field.*` 参数。
    pub target: String,
}

fn resolve(action: &Option<Closure<String>>, default: &str, ctx: &ClosureCtx<'_>) -> String {
    action
        .as_ref()
        .map_or_else(|| default.to_string(), |action| action.get(ctx))
}

field_builders!(Builder);
