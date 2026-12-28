//! Card：内容卡片容器。标题、extra 操作区、封面图、正文子 schema、底部操作与加载骨架共用一套外壳；`CardSection` 用于跳出卡片默认内边距、贴满卡片宽度的分区。

mod chrome;
mod section;
#[cfg(test)]
mod tests;

pub use chrome::Card;
pub use section::CardSection;

use crate::sdui::RenderSink;
use crate::sdui::schema::{ClosureCtx, Condition, SchemaNode, SchemaSource};

/// Card 样式表。只有用到本模块的组件时才随 `RenderSink` 上浮。
pub(crate) fn card_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/card.css")
}

macro_rules! card_visibility_builders {
    () => {
        pub fn visible(mut self, visible: impl $crate::sdui::schema::IntoClosure<bool>) -> Self {
            self.visible = visible.into_closure();
            self
        }

        pub fn hidden(self) -> Self {
            self.hidden_if(true)
        }

        pub fn hidden_if(mut self, hidden: impl $crate::sdui::schema::IntoClosure<bool>) -> Self {
            let hidden = hidden.into_closure();
            self.visible = $crate::sdui::schema::Closure::new(move |ctx| !hidden.get(ctx));
            self
        }
    };
}
pub(super) use card_visibility_builders;

macro_rules! card_condition_builders {
    () => {
        pub fn visible_when(mut self, condition: $crate::sdui::schema::Condition) -> Self {
            self.visible_when = Some(condition);
            self
        }

        pub fn hidden_when(self, condition: $crate::sdui::schema::Condition) -> Self {
            self.visible_when(condition.not())
        }
    };
}
pub(super) use card_condition_builders;

pub(super) fn effective_condition(
    ctx: &ClosureCtx<'_>,
    own: Option<&Condition>,
) -> Option<Condition> {
    match (ctx.inherited_condition(), own) {
        (Some(parent), Some(own)) => Some(parent.clone().and(own.clone())),
        (Some(parent), None) => Some(parent.clone()),
        (None, Some(own)) => Some(own.clone()),
        (None, None) => None,
    }
}

pub(super) fn style_attribute(declarations: Vec<String>) -> Option<String> {
    (!declarations.is_empty()).then(|| declarations.join(";"))
}

pub(super) fn render_children(
    schema: &SchemaSource,
    children: &[SchemaNode],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    schema.get(ctx).render(ctx, sink);
    for child in children {
        child.render(ctx, sink);
    }
}
