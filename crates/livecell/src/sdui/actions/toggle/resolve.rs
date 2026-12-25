use super::ToggleAction;
use crate::sdui::actions::{Action, Modal};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, lookup};
use crate::sdui::value::is_truthy;
use crate::sdui::{OverlayPlacement, Popconfirm, PreEscaped, RenderSink};
use serde_json::Value;

/// 切换动作在某行或当前记录上下文下的求值结果，供渲染、`ActionSet` 与 Fly 复用。
pub(crate) struct ToggleResolution {
    #[allow(dead_code)]
    pub(crate) currently_on: bool,
    pub(crate) next_value: Value,
    pub(crate) value_field: String,
    pub(crate) label: String,
    pub(crate) success: Option<String>,
    pub(crate) confirm_title: Option<String>,
    pub(crate) confirm_description: Option<String>,
    pub(crate) confirm_color: Color,
    pub(crate) confirm_label: Option<String>,
    pub(crate) cancel_label: Option<String>,
    pub(crate) popconfirm_placement: Option<OverlayPlacement>,
    pub(crate) use_modal: bool,
    pub(crate) color: Color,
    icon: Option<PreEscaped<String>>,
    tooltip: Option<String>,
}

impl ToggleAction {
    pub fn confirm_turn_off_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_off.confirm_label = Some(label.into_closure());
        self
    }

    pub fn cancel_turn_off_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_off.cancel_label = Some(label.into_closure());
        self
    }

    pub fn confirm_turn_on_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_on.confirm_label = Some(label.into_closure());
        self
    }

    pub fn cancel_turn_on_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.turn_on.cancel_label = Some(label.into_closure());
        self
    }

    pub fn confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.confirm_label = Some(label.into_closure());
        self
    }

    pub fn cancel_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.cancel_label = Some(label.into_closure());
        self
    }

    pub fn popconfirm_placement(mut self, placement: OverlayPlacement) -> Self {
        self.popconfirm_placement = Some(placement);
        self
    }

    pub(crate) fn resolve_toggle(&self, ctx: &ClosureCtx<'_>) -> ToggleResolution {
        let currently_on = if let Some(state) = &self.state {
            state.get(ctx)
        } else {
            let raw = ctx
                .get(&self.field)
                .or_else(|| ctx.record().and_then(|rec| lookup(rec, &self.field)));
            match &self.when_value {
                Some(expected) => raw == Some(expected),
                None => is_truthy(raw),
            }
        };
        let side = if currently_on {
            &self.turn_off
        } else {
            &self.turn_on
        };
        let next_value = if currently_on {
            self.off_value.clone()
        } else {
            self.on_value.clone()
        };
        let color = side
            .color
            .as_ref()
            .map_or_else(|| self.chrome.color.get(ctx), |c| c.get(ctx));
        let confirm_color = side.confirm_color.as_ref().map_or(color, |c| c.get(ctx));
        let fallback_success = self
            .call
            .as_ref()
            .and_then(|call| call.success.as_ref())
            .or(self.pending_success.as_ref());
        ToggleResolution {
            currently_on,
            next_value,
            value_field: self
                .value_field
                .clone()
                .unwrap_or_else(|| self.field.clone()),
            label: side
                .label
                .as_ref()
                .map_or_else(|| self.chrome.label.get(ctx), |l| l.get(ctx)),
            success: side
                .success
                .as_ref()
                .or(fallback_success)
                .map(|s| s.get(ctx)),
            confirm_title: side.confirm_title.as_ref().map(|t| t.get(ctx)),
            confirm_description: side.confirm_description.as_ref().map(|d| d.get(ctx)),
            confirm_color,
            confirm_label: side
                .confirm_label
                .as_ref()
                .or(self.confirm_label.as_ref())
                .map(|l| l.get(ctx)),
            cancel_label: side
                .cancel_label
                .as_ref()
                .or(self.cancel_label.as_ref())
                .map(|l| l.get(ctx)),
            popconfirm_placement: self.popconfirm_placement,
            use_modal: self.use_modal,
            color,
            icon: side
                .icon
                .as_ref()
                .or(self.chrome.icon.as_ref())
                .map(|i| i.get(ctx)),
            tooltip: side
                .tooltip
                .as_ref()
                .or(self.chrome.tooltip.as_ref())
                .map(|t| t.get(ctx)),
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let bound;
        let ctx = match &self.record {
            Some(record) => {
                bound = ctx.for_action_record(record);
                &bound
            }
            None => ctx,
        };
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let res = self.resolve_toggle(ctx);
        let mut chrome = self.chrome.clone();
        chrome.label = Closure::value(res.label);
        chrome.color = Closure::value(res.color);
        if let Some(icon) = res.icon {
            chrome.icon = Some(Closure::value(icon));
        }
        if let Some(tooltip) = res.tooltip {
            chrome.tooltip = Some(Closure::value(tooltip));
        }
        let name = self.name.get(ctx);
        let key = self.key.as_ref().map(|k| k.get(ctx));
        let arguments = self.arguments.get(ctx);
        let metadata = self.metadata.get(ctx);

        let mut modal = None;
        if let Some(title) = res.confirm_title {
            if !res.use_modal {
                let mut pop = Popconfirm::make(name)
                    .title(title)
                    .confirm_color(res.confirm_color)
                    .placement(res.popconfirm_placement.unwrap_or(OverlayPlacement::Top))
                    .resolved_wire(arguments, metadata);
                pop.chrome = chrome;
                if let Some(key) = key {
                    pop = pop.key(key);
                }
                if let Some(desc) = res.confirm_description {
                    pop = pop.description(desc);
                }
                if let Some(label) = res.confirm_label {
                    pop = pop.confirm_label(label);
                }
                if let Some(label) = res.cancel_label {
                    pop = pop.cancel_label(label);
                }
                pop.render_with_context(ctx, sink);
                return;
            }
            let mut m = Modal::make(title).color(res.confirm_color);
            if let Some(desc) = res.confirm_description {
                m = m.description(desc);
            }
            if let Some(label) = res.confirm_label {
                m = m.submit_label(label);
            }
            if let Some(label) = res.cancel_label {
                m = m.cancel_label(label);
            }
            modal = Some(m);
        }

        let mut action = Action::make(name);
        *action.chrome_mut() = chrome;
        if let Some(key) = key {
            action = action.key(key);
        }
        if let Some(m) = modal {
            action = action.modal(m);
        }
        action
            .resolved_wire(arguments, metadata)
            .render_with_context(ctx, sink);
    }
}
