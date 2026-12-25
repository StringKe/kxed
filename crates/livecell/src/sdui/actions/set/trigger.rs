use super::super::{Action, ProcedureCall, ToggleAction, chrome::ActionChrome};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, SchemaSource};
use crate::sdui::{Popconfirm, RenderSink};
use serde_json::Value;

/// `ActionSet` 收入的触发方式：按钮式 `Action`（可带 modal）、行内 `Popconfirm` 或二态 `ToggleAction`，都要先 `.run(procedure)`。
#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ActionTrigger {
    Action(Action),
    Popconfirm(Popconfirm),
    Toggle(ToggleAction),
}

impl From<Action> for ActionTrigger {
    fn from(action: Action) -> Self {
        Self::Action(action)
    }
}

impl From<Popconfirm> for ActionTrigger {
    fn from(popconfirm: Popconfirm) -> Self {
        Self::Popconfirm(popconfirm)
    }
}

impl From<ToggleAction> for ActionTrigger {
    fn from(toggle: ToggleAction) -> Self {
        Self::Toggle(toggle)
    }
}

impl ActionTrigger {
    pub(super) fn name(&self) -> String {
        let ctx = ClosureCtx::empty();
        match self {
            Self::Action(action) => action.name_with(&ctx),
            Self::Popconfirm(popconfirm) => popconfirm.action_name(&ctx),
            Self::Toggle(toggle) => toggle.name_with(&ctx),
        }
    }

    pub(super) fn call(&self) -> Option<&ProcedureCall> {
        match self {
            Self::Action(action) => action.call.as_ref(),
            Self::Popconfirm(popconfirm) => popconfirm.call.as_ref(),
            Self::Toggle(toggle) => toggle.call.as_ref(),
        }
    }

    pub(super) fn chrome(&self) -> &ActionChrome {
        match self {
            Self::Action(action) => action.chrome(),
            Self::Popconfirm(popconfirm) => &popconfirm.chrome,
            Self::Toggle(toggle) => toggle.chrome(),
        }
    }

    pub(super) fn chrome_mut(&mut self) -> &mut ActionChrome {
        match self {
            Self::Action(action) => action.chrome_mut(),
            Self::Popconfirm(popconfirm) => &mut popconfirm.chrome,
            Self::Toggle(toggle) => toggle.chrome_mut(),
        }
    }

    pub(super) fn modal_form(&self) -> Option<SchemaSource> {
        match self {
            Self::Action(action) => action.modal_form(),
            Self::Popconfirm(_) | Self::Toggle(_) => None,
        }
    }

    pub(super) fn fills_from_record(&self) -> bool {
        match self {
            Self::Action(action) => action.fills_from_record(),
            Self::Popconfirm(_) | Self::Toggle(_) => false,
        }
    }

    pub(super) fn row_bound(
        self,
        key: impl IntoClosure<String>,
        arguments: impl IntoClosure<Vec<Value>>,
    ) -> Self {
        match self {
            Self::Action(action) => Self::Action(action.key(key).row_arguments(arguments)),
            Self::Popconfirm(popconfirm) => Self::Popconfirm(popconfirm.row_bound(key, arguments)),
            Self::Toggle(toggle) => Self::Toggle(toggle.row_bound(key, arguments)),
        }
    }

    pub(super) fn set_visible(&mut self, visible: Closure<bool>) {
        self.chrome_mut().visible = visible;
    }
}

impl SchemaComponent for ActionTrigger {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self {
            Self::Action(action) => action.render_schema(ctx, sink),
            Self::Popconfirm(popconfirm) => popconfirm.render_schema(ctx, sink),
            Self::Toggle(toggle) => toggle.render_schema(ctx, sink),
        }
    }
}
