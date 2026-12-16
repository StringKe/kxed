//! 行内动作列与上层动作系统（如 Fly `ActionState`）的解耦桥接契约。
//! SDUI 只依赖本模块的 `BoundRowAction` 与 `RowActionBindings` trait，不引入 `fly`。

use super::prepared::PreparedColumn;
use crate::sdui::actions::Modal;
use crate::sdui::menu::MenuItem;
use crate::sdui::overlay::OverlayPlacement;
use crate::sdui::schema::{Closure, ClosureCtx, Color};
use crate::sdui::Popconfirm;
use serde_json::Value;

/// 行内列动作解析后的触发模式。
#[derive(Clone)]
pub enum BoundRowAction {
    /// 点击后直接向服务端派发动作。
    Direct {
        action: String,
        arguments: Vec<Value>,
        metadata: Value,
        procedure: Option<&'static str>,
    },
    /// 点击后先弹出气泡确认框，确认后再派发动作。
    Popconfirm {
        action: String,
        key: String,
        arguments: Vec<Value>,
        metadata: Value,
        title: String,
        description: Option<String>,
        confirm_label: Option<String>,
        cancel_label: Option<String>,
        confirm_color: Color,
        placement: OverlayPlacement,
        procedure: Option<&'static str>,
    },
    /// 点击后打开带当前记录上下文的弹窗，提交时再派发动作。
    ModalTrigger {
        action: String,
        key: String,
        arguments: Vec<Value>,
        metadata: Value,
        label: String,
        color: Color,
        modal: Box<Modal>,
        procedure: Option<&'static str>,
    },
}

impl BoundRowAction {
    /// 构造直接触发模式。
    pub fn direct(action: impl Into<String>, arguments: Vec<Value>) -> Self {
        Self::Direct {
            action: action.into(),
            arguments,
            metadata: Value::Object(Default::default()),
            procedure: None,
        }
    }

    /// 构造气泡确认模式。
    pub fn popconfirm(
        action: impl Into<String>,
        key: impl Into<String>,
        title: impl Into<String>,
        arguments: Vec<Value>,
    ) -> Self {
        Self::Popconfirm {
            action: action.into(),
            key: key.into(),
            arguments,
            metadata: Value::Object(Default::default()),
            title: title.into(),
            description: None,
            confirm_label: None,
            cancel_label: None,
            confirm_color: Color::Danger,
            placement: OverlayPlacement::Start,
            procedure: None,
        }
    }

    /// 构造弹窗确认/表单模式。
    pub fn modal(
        action: impl Into<String>,
        key: impl Into<String>,
        modal: Modal,
        arguments: Vec<Value>,
    ) -> Self {
        Self::ModalTrigger {
            action: action.into(),
            key: key.into(),
            arguments,
            metadata: Value::Object(Default::default()),
            label: String::new(),
            color: Color::Primary,
            modal: Box::new(modal),
            procedure: None,
        }
    }

    pub fn metadata(mut self, value: Value) -> Self {
        match &mut self {
            Self::Direct { metadata, .. }
            | Self::Popconfirm { metadata, .. }
            | Self::ModalTrigger { metadata, .. } => *metadata = value,
        }
        self
    }

    pub fn procedure(mut self, name: &'static str) -> Self {
        match &mut self {
            Self::Direct { procedure, .. }
            | Self::Popconfirm { procedure, .. }
            | Self::ModalTrigger { procedure, .. } => *procedure = Some(name),
        }
        self
    }

    pub fn description(mut self, text: impl Into<String>) -> Self {
        if let Self::Popconfirm { description, .. } = &mut self {
            *description = Some(text.into());
        }
        self
    }

    pub fn confirm_label(mut self, text: impl Into<String>) -> Self {
        if let Self::Popconfirm { confirm_label, .. } = &mut self {
            *confirm_label = Some(text.into());
        }
        self
    }

    pub fn cancel_label(mut self, text: impl Into<String>) -> Self {
        if let Self::Popconfirm { cancel_label, .. } = &mut self {
            *cancel_label = Some(text.into());
        }
        self
    }

    pub fn confirm_color(mut self, color: Color) -> Self {
        if let Self::Popconfirm { confirm_color, .. } = &mut self {
            *confirm_color = color;
        }
        self
    }

    pub fn placement(mut self, value: OverlayPlacement) -> Self {
        if let Self::Popconfirm { placement, .. } = &mut self {
            *placement = value;
        }
        self
    }

    pub fn label(mut self, text: impl Into<String>) -> Self {
        if let Self::ModalTrigger { label, .. } = &mut self {
            *label = text.into();
        }
        self
    }

    pub fn color(mut self, value: Color) -> Self {
        if let Self::ModalTrigger { color, .. } = &mut self {
            *color = value;
        }
        self
    }

    pub fn action_name(&self) -> &str {
        match self {
            Self::Direct { action, .. }
            | Self::Popconfirm { action, .. }
            | Self::ModalTrigger { action, .. } => action,
        }
    }

    pub fn target_procedure(&self) -> Option<&'static str> {
        match self {
            Self::Direct { procedure, .. }
            | Self::Popconfirm { procedure, .. }
            | Self::ModalTrigger { procedure, .. } => *procedure,
        }
    }

    pub fn push_argument(mut self, value: Value) -> Self {
        match &mut self {
            Self::Direct { arguments, .. }
            | Self::Popconfirm { arguments, .. }
            | Self::ModalTrigger { arguments, .. } => arguments.push(value),
        }
        self
    }
}

/// 行动作绑定接口：由应用层或 Fly 注入表格，供行内动作列裁决权限与解析触发模式。
pub trait RowActionBindings: Send + Sync {
    /// 判断当前记录是否有权执行指定动作。
    fn is_allowed(&self, action: &str, record_key: &str) -> bool;

    /// 在行上下文下解析动作的触发方式与 wire 参数；无权或未配置时返回 `None`。
    fn resolve(
        &self,
        action: &str,
        record_key: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<BoundRowAction>;
}

/// 方向性/选项级列确认配置，供开关列与选择列共用。
#[derive(Clone, Default)]
pub(crate) struct ConfirmConfig {
    pub title: Option<Closure<String>>,
    pub description: Option<Closure<String>>,
    pub color: Option<Closure<Color>>,
}

impl ConfirmConfig {
    pub fn has_title(&self) -> bool {
        self.title.is_some()
    }

    pub fn resolve(&self, ctx: &ClosureCtx<'_>) -> (Option<String>, Option<String>, Option<Color>) {
        (
            self.title.as_ref().map(|t| t.get(ctx)),
            self.description.as_ref().map(|d| d.get(ctx)),
            self.color.as_ref().map(|c| c.get(ctx)),
        )
    }
}

/// 按列注入的行动作绑定裁决权限并解析触发模式；未注入绑定时退回直接触发。
pub(crate) fn resolve_cell_action(
    action: &str,
    cell: &PreparedColumn<'_>,
    default_args: Vec<Value>,
) -> Option<BoundRowAction> {
    let row_key = cell.key();
    match cell.row_action_bindings() {
        Some(bindings) => bindings
            .is_allowed(action, row_key)
            .then(|| bindings.resolve(action, row_key, cell.ctx()))
            .flatten(),
        None => Some(BoundRowAction::direct(action, default_args)),
    }
}

/// 收集非空且不重复的动作名，保持声明顺序。
pub(crate) fn push_unique_action(names: &mut Vec<String>, name: &str) {
    if !name.is_empty() && !names.iter().any(|existing| existing == name) {
        names.push(name.to_string());
    }
}

/// 菜单内 Popconfirm 菜单项的构造参数。
pub(crate) struct PopconfirmMenuSpec {
    pub action: String,
    pub label: String,
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub confirm_color: Color,
    pub placement: OverlayPlacement,
    pub confirm_label: Option<String>,
    pub cancel_label: Option<String>,
    pub item_color: Option<Color>,
    pub arguments: Vec<Value>,
    pub metadata: Value,
}

/// 由行绑定与列覆盖项构造菜单内的 Popconfirm 菜单项。
pub(crate) fn popconfirm_menu_item(spec: PopconfirmMenuSpec) -> MenuItem {
    let mut pop = Popconfirm::make(spec.action)
        .label(spec.label)
        .title(spec.title)
        .confirm_color(spec.confirm_color)
        .placement(spec.placement)
        .key(spec.key)
        .resolved_wire(spec.arguments, spec.metadata);
    if let Some(desc) = spec.description {
        pop = pop.description(desc);
    }
    if let Some(text) = spec.confirm_label {
        pop = pop.confirm_label(text);
    }
    if let Some(text) = spec.cancel_label {
        pop = pop.cancel_label(text);
    }
    if let Some(color) = spec.item_color {
        pop = pop.color(color);
    }
    MenuItem::popconfirm(pop)
}
