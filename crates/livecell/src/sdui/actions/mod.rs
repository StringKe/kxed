//! action：按钮、链接、确认弹窗与分组。四者共用 `ActionChrome`，新增 action 类型只需要实现自己的调用语义，外观、授权、图标与快捷键由 `action_builders!` 一次补齐。

mod action;
mod builders;
mod button;
pub mod chrome;
mod group;
mod keybinding;
mod link;
mod modal;
mod presets;
mod scope;
mod set;
#[cfg(test)]
mod tests;

pub use crate::sdui::schema::IconPosition;
pub use action::Action;
pub(crate) use action::ProcedureCall;
pub use builders::{
    action_builders, action_chrome_builders, action_control_builders, action_keybinding_builders,
    action_modal_builders,
};
pub use button::Button;
pub use chrome::ActionChrome;
pub use group::{ActionGroup, ActionGroupAlignment};
pub use link::Link;
pub use modal::{modal_field, modal_scope, Modal, MODAL_FIELD_ROOT};
pub use presets::{CreateAction, DeleteAction, EditAction, ReplicateAction, ViewAction};
pub use set::{ActionOutcome, ActionPlacement, ActionSet, ActionTrigger};

macro_rules! schema_action {
    ($($action:ty),+ $(,)?) => {$(
        impl crate::sdui::schema::SchemaComponent for $action {
            fn render_schema(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> crate::sdui::Html {
                self.render_with_context(ctx)
            }
        }
    )+};
}

schema_action!(Action, ActionGroup, Button, Link);
