//! 二态快捷切换动作：按当前记录布尔/标量态切换外观与方向性确认（默认就地 `Popconfirm`，可选 `Modal`）。

mod resolve;

use super::ProcedureCall;
use super::builders::{
    action_chrome_builders, action_control_builders, action_hidden_label_builders,
};
use super::chrome::ActionChrome;
use crate::sdui::i18n::msg;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::{OverlayPlacement, PreEscaped};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct DirectionSide {
    pub label: Option<Closure<String>>,
    pub color: Option<Closure<Color>>,
    pub icon: Option<Closure<PreEscaped<String>>>,
    pub tooltip: Option<Closure<String>>,
    pub success: Option<Closure<String>>,
    pub confirm_title: Option<Closure<String>>,
    pub confirm_description: Option<Closure<String>>,
    pub confirm_color: Option<Closure<Color>>,
    pub confirm_label: Option<Closure<String>>,
    pub cancel_label: Option<Closure<String>>,
}

#[derive(Clone)]
pub struct ToggleAction {
    pub(super) name: Closure<String>,
    pub(super) field: String,
    pub(super) value_field: Option<String>,
    chrome: ActionChrome,
    pub(super) key: Option<Closure<String>>,
    pub(super) arguments: Closure<Vec<Value>>,
    pub(super) metadata: Closure<Value>,
    pub(super) call: Option<ProcedureCall>,
    pub(super) pending_input: Option<Closure<Value>>,
    pub(super) pending_success: Option<Closure<String>>,
    wired: bool,
    pub(super) record: Option<Arc<Value>>,
    pub(super) state: Option<Closure<bool>>,
    pub(super) when_value: Option<Value>,
    pub(super) on_value: Value,
    pub(super) off_value: Value,
    pub(super) turn_on: DirectionSide,
    pub(super) turn_off: DirectionSide,
    pub(super) confirm_label: Option<Closure<String>>,
    pub(super) cancel_label: Option<Closure<String>>,
    pub(super) popconfirm_placement: Option<OverlayPlacement>,
    pub(super) use_modal: bool,
}

impl ToggleAction {
    pub fn make(name: impl IntoClosure<String>, field: impl Into<String>) -> Self {
        Self {
            name: name.into_closure(),
            field: field.into(),
            value_field: None,
            chrome: ActionChrome::new(msg("sdui-action")),
            key: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            call: None,
            pending_input: None,
            pending_success: None,
            wired: false,
            record: None,
            state: None,
            when_value: None,
            on_value: Value::Bool(true),
            off_value: Value::Bool(false),
            turn_on: DirectionSide::default(),
            turn_off: DirectionSide::default(),
            confirm_label: None,
            cancel_label: None,
            popconfirm_placement: None,
            use_modal: false,
        }
    }

    pub fn enable_disable(name: impl IntoClosure<String>, field: impl Into<String>) -> Self {
        Self::make(name, field)
            .turn_on_label(msg("sdui-action-enable"))
            .turn_off_label(msg("sdui-action-disable"))
            .turn_off_color(Color::Warning)
            .confirm_turn_off(msg("sdui-action-disable-heading"))
    }

    pub fn publish_unpublish(name: impl IntoClosure<String>, field: impl Into<String>) -> Self {
        Self::make(name, field)
            .turn_on_label(msg("sdui-action-publish"))
            .turn_off_label(msg("sdui-action-unpublish"))
    }

    pub fn pin_unpin(name: impl IntoClosure<String>, field: impl Into<String>) -> Self {
        Self::make(name, field)
            .turn_on_label(msg("sdui-action-pin"))
            .turn_off_label(msg("sdui-action-unpin"))
    }

    pub fn state_using(
        mut self,
        f: impl Fn(&ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.state = Some(Closure::new(f));
        self.when_value = None;
        self
    }

    pub fn checked(mut self, checked: impl IntoClosure<bool>) -> Self {
        self.state = Some(checked.into_closure());
        self.when_value = None;
        self
    }

    pub fn when_value(mut self, value: impl Into<Value>) -> Self {
        self.when_value = Some(value.into());
        self.state = None;
        self
    }

    pub fn values(mut self, on_value: impl Into<Value>, off_value: impl Into<Value>) -> Self {
        self.on_value = on_value.into();
        self.off_value = off_value.into();
        self
    }

    pub fn value_field(mut self, field: impl Into<String>) -> Self {
        self.value_field = Some(field.into());
        self
    }

    pub fn turn_on_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_on.label = Some(label.into_closure());
        self
    }

    pub fn turn_off_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_off.label = Some(label.into_closure());
        self
    }

    pub fn turn_on_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.turn_on.color = Some(color.into_closure());
        self
    }

    pub fn turn_off_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.turn_off.color = Some(color.into_closure());
        self
    }

    pub fn turn_on_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.turn_on.icon = Some(icon.into_closure());
        self
    }

    pub fn turn_off_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.turn_off.icon = Some(icon.into_closure());
        self
    }

    pub fn turn_on_tooltip(mut self, tooltip: impl IntoClosure<String>) -> Self {
        self.turn_on.tooltip = Some(tooltip.into_closure());
        self
    }

    pub fn turn_off_tooltip(mut self, tooltip: impl IntoClosure<String>) -> Self {
        self.turn_off.tooltip = Some(tooltip.into_closure());
        self
    }

    pub fn turn_on_success(mut self, text: impl IntoClosure<String>) -> Self {
        self.turn_on.success = Some(text.into_closure());
        self
    }

    pub fn turn_off_success(mut self, text: impl IntoClosure<String>) -> Self {
        self.turn_off.success = Some(text.into_closure());
        self
    }

    pub fn confirm_turn_off(mut self, title: impl IntoClosure<String>) -> Self {
        self.turn_off.confirm_title = Some(title.into_closure());
        self
    }

    pub fn confirm_turn_off_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.turn_off.confirm_description = Some(description.into_closure());
        self
    }

    pub fn confirm_turn_off_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.turn_off.confirm_color = Some(color.into_closure());
        self
    }

    pub fn confirm_turn_on(mut self, title: impl IntoClosure<String>) -> Self {
        self.turn_on.confirm_title = Some(title.into_closure());
        self
    }

    pub fn confirm_turn_on_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.turn_on.confirm_description = Some(description.into_closure());
        self
    }

    pub fn confirm_turn_on_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.turn_on.confirm_color = Some(color.into_closure());
        self
    }

    pub fn confirm_both(
        self,
        turn_on_title: impl IntoClosure<String>,
        turn_off_title: impl IntoClosure<String>,
    ) -> Self {
        self.confirm_turn_on(turn_on_title)
            .confirm_turn_off(turn_off_title)
    }

    pub fn requires_modal_confirmation(mut self) -> Self {
        self.use_modal = true;
        self
    }

    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.refuse_mixing(".arguments");
        self.arguments = arguments.into_closure();
        self.wired = true;
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.refuse_mixing(".metadata");
        self.metadata = metadata.into_closure();
        self.wired = true;
        self
    }

    /// 点击后经 [`crate::sdui::ActionSet`] 调用这个 procedure，与 `.arguments` / `.metadata` 互斥。
    pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
        self.refuse_mixing(".run");
        let procedure = procedure.into();
        crate::sdui::record_procedure_use(procedure, crate::sdui::ProcedureUsage::Action);
        self.call = Some(ProcedureCall {
            procedure,
            input: self.pending_input.take(),
            success: self.pending_success.take(),
        });
        self
    }

    pub fn input(mut self, input: impl IntoClosure<Value>) -> Self {
        let input = input.into_closure();
        match &mut self.call {
            Some(call) => call.input = Some(input),
            None => self.pending_input = Some(input),
        }
        self
    }

    pub fn success(mut self, text: impl IntoClosure<String>) -> Self {
        let text = text.into_closure();
        match &mut self.call {
            Some(call) => call.success = Some(text),
            None => self.pending_success = Some(text),
        }
        self
    }

    fn refuse_mixing(&self, adding: &str) {
        let mixed = match adding {
            ".run" => self.wired,
            _ => self.call.is_some(),
        };
        if mixed {
            panic!(
                "toggle action `{}` mixes .run with .arguments or .metadata (adding {adding})",
                self.name.get(&ClosureCtx::empty())
            );
        }
    }

    pub(crate) fn row_bound(
        mut self,
        key: impl IntoClosure<String>,
        arguments: impl IntoClosure<Vec<Value>>,
    ) -> Self {
        self.key = Some(key.into_closure());
        self.arguments = arguments.into_closure();
        self
    }

    #[allow(dead_code)]
    pub(crate) fn with_record(mut self, record: Arc<Value>) -> Self {
        self.record = Some(record);
        self
    }

    pub(crate) fn name_with(&self, ctx: &ClosureCtx<'_>) -> String {
        self.name.get(ctx)
    }

    pub(crate) fn chrome(&self) -> &ActionChrome {
        &self.chrome
    }

    pub(crate) fn chrome_mut(&mut self) -> &mut ActionChrome {
        &mut self.chrome
    }

    #[allow(dead_code)]
    pub(crate) fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.is_rendered(ctx)
    }
}

action_chrome_builders!(ToggleAction);
action_hidden_label_builders!(ToggleAction);
action_control_builders!(ToggleAction);
