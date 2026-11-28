//! 预制 action：只配好 label、颜色与确认文案的构造函数，返回的就是普通 `Action`。kxed 没有 ORM，删除、编辑、复制的真实行为全部由 handler 自己实现，这些类型不绑定任何持久化语义，也不假设记录来自哪个存储。

use super::Action;
use crate::sdui::i18n::msg;
use crate::sdui::schema::{Color, IntoClosure};

/// 删除动作：danger 描边触发，确认框里的实心 danger 按钮才执行。真正的删除由 handler 在收到调用后执行。
pub struct DeleteAction;

impl DeleteAction {
    /// 默认动作名 `delete`。
    pub fn make() -> Action {
        Self::named("delete")
    }

    pub fn named(name: impl IntoClosure<String>) -> Action {
        Action::make(name)
            .label(msg("sdui-action-delete"))
            .color(Color::Danger)
            .outlined()
            .modal_heading(msg("sdui-action-delete-heading"))
            .modal_description(msg("sdui-action-delete-description"))
            .modal_submit_label(msg("sdui-action-delete"))
            .modal_color(Color::Danger)
    }
}

/// 编辑动作：不带确认框，通常在 handler 里打开表单或跳转。次要操作，用中性描边。
pub struct EditAction;

impl EditAction {
    /// 默认动作名 `edit`。
    pub fn make() -> Action {
        Self::named("edit")
    }

    pub fn named(name: impl IntoClosure<String>) -> Action {
        Action::make(name)
            .label(msg("sdui-action-edit"))
            .color(Color::Default)
            .outlined()
    }
}

/// 查看动作：只读入口，中性描边。
pub struct ViewAction;

impl ViewAction {
    /// 默认动作名 `view`。
    pub fn make() -> Action {
        Self::named("view")
    }

    pub fn named(name: impl IntoClosure<String>) -> Action {
        Action::make(name)
            .label(msg("sdui-action-view"))
            .color(Color::Default)
            .outlined()
    }
}

/// 新建动作：主操作配色，通常放在页面或表格的工具条上。
pub struct CreateAction;

impl CreateAction {
    /// 默认动作名 `create`。
    pub fn make() -> Action {
        Self::named("create")
    }

    pub fn named(name: impl IntoClosure<String>) -> Action {
        Action::make(name)
            .label(msg("sdui-action-create"))
            .color(Color::Primary)
    }
}

/// 复制动作：默认带确认框，避免误触在列表里造出一份重复数据。
pub struct ReplicateAction;

impl ReplicateAction {
    /// 默认动作名 `replicate`。
    pub fn make() -> Action {
        Self::named("replicate")
    }

    pub fn named(name: impl IntoClosure<String>) -> Action {
        Action::make(name)
            .label(msg("sdui-action-replicate"))
            .color(Color::Default)
            .outlined()
            .modal_heading(msg("sdui-action-replicate-heading"))
            .modal_description(msg("sdui-action-replicate-description"))
            .modal_submit_label(msg("sdui-action-replicate"))
    }
}
