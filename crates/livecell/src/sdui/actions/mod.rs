//! action：按钮、链接、确认弹窗与分组。四者共用 `ActionChrome`，新增 action 类型只需要实现自己的调用语义，外观、授权、图标与快捷键由 `action_builders!` 一次补齐。

mod action;
mod builders;
mod button;
pub mod chrome;
mod copy_button;
mod diagnostic;
mod group;
mod keybinding;
mod link;
mod modal;
mod post_form;
mod presets;
mod scope;
mod set;
#[cfg(test)]
mod tests;
mod toggle;

pub use crate::sdui::schema::IconPosition;
pub use action::Action;
pub(crate) use action::ProcedureCall;
pub use builders::{
    action_builders, action_chrome_builders, action_control_builders, action_hidden_label_builders,
    action_keybinding_builders, action_modal_builders,
};
pub use button::{ActionIcon, Button};
pub use chrome::ActionChrome;
pub use copy_button::CopyButton;
pub use diagnostic::{ActionDiagnostic, DiagnosticHealth};
pub use group::{ActionGroup, ActionGroupAlignment};
pub use link::Link;
#[cfg(feature = "fly")]
pub(crate) use modal::render::TRANSITION as MODAL_TRANSITION;
#[cfg(feature = "fly")]
pub(crate) use modal::slide_over::MODAL_RESETS;
#[cfg(test)]
pub(crate) use modal::testing as modal_testing;
pub use modal::{MODAL_FIELD_ROOT, Modal, modal_field, modal_open_field, modal_scope};
pub use post_form::PostForm;
pub use presets::{CreateAction, DeleteAction, EditAction, ReplicateAction, ViewAction};
pub use set::{ActionOutcome, ActionPlacement, ActionRecords, ActionSet, ActionTrigger};
pub use toggle::ToggleAction;

crate::sdui::schema::impl_schema_render!(
    Action,
    ActionGroup,
    Button,
    CopyButton,
    Link,
    PostForm,
    ToggleAction
);
