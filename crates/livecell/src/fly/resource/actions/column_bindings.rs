use super::state::{ActionState, action_key_for_namespace, method_for_namespace};
use super::{ActionScope, ResourceAction};
use crate::sdui::{
    BoundRowAction, ClosureCtx, Color, IntoClosure, Modal, OverlayPlacement, RenderOperation,
    RowActionBindings, Viewer,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

struct ActionRowBindings {
    namespace: Option<String>,
    actions: BTreeMap<String, ResourceAction>,
    allowed: BTreeMap<String, BTreeSet<Option<String>>>,
    records: BTreeSet<String>,
    record_values: BTreeMap<String, Value>,
    viewer: Viewer,
}

impl ResourceAction {
    /// 便捷配置开关开启方向的确认标题，直接转发到 `configure_toggle`。
    #[must_use]
    pub fn confirm_turn_on(self, title: impl IntoClosure<String>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_on(title))
    }

    #[must_use]
    pub fn confirm_turn_on_description(self, description: impl IntoClosure<String>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_on_description(description))
    }

    #[must_use]
    pub fn confirm_turn_on_color(self, color: impl IntoClosure<Color>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_on_color(color))
    }

    /// 便捷配置开关关闭方向的确认标题，直接转发到 `configure_toggle`。
    #[must_use]
    pub fn confirm_turn_off(self, title: impl IntoClosure<String>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_off(title))
    }

    #[must_use]
    pub fn confirm_turn_off_description(self, description: impl IntoClosure<String>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_off_description(description))
    }

    #[must_use]
    pub fn confirm_turn_off_color(self, color: impl IntoClosure<Color>) -> Self {
        self.configure_toggle(|toggle| toggle.confirm_turn_off_color(color))
    }
}

impl ActionState {
    /// 供 `ActionToggleColumn` / `ActionSelectColumn` 解析行级授权、可见性与触发模式。
    pub fn row_action_bindings(&self) -> Arc<dyn RowActionBindings> {
        let actions = self
            .actions
            .iter()
            .filter(|action| action.scope == ActionScope::Record)
            .map(|action| (action.name.clone(), action.clone()))
            .collect();
        Arc::new(ActionRowBindings {
            namespace: self.namespace.clone(),
            actions,
            allowed: self.allowed.clone(),
            records: self.records.clone(),
            record_values: self.record_values.clone(),
            viewer: self.viewer.clone().unwrap_or_else(Viewer::anonymous),
        })
    }
}

impl RowActionBindings for ActionRowBindings {
    fn is_allowed(&self, action_name: &str, record_key: &str) -> bool {
        let Some(action) = self.actions.get(action_name) else {
            return false;
        };
        let granted = self.allowed.get(action_name).is_some_and(|grants| {
            grants.contains(&Some(record_key.to_owned()))
                || (grants.contains(&None) && self.records.contains(record_key))
        });
        if !granted {
            return false;
        }
        let errors = BTreeMap::new();
        if let Some(record) = self.record_values.get(record_key) {
            let ctx = ClosureCtx::for_render(
                &errors,
                record,
                &self.viewer,
                RenderOperation::Direct,
                false,
            )
            .with_record(record);
            return is_action_rendered(action, &ctx);
        }
        if !action.visibility_rules.is_empty() {
            return false;
        }
        let empty = Value::Null;
        let ctx = ClosureCtx::for_render(
            &errors,
            &empty,
            &self.viewer,
            RenderOperation::Direct,
            false,
        );
        is_action_rendered(action, &ctx)
    }

    fn resolve(
        &self,
        action_name: &str,
        record_key: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<BoundRowAction> {
        if !self.is_allowed(action_name, record_key) {
            return None;
        }
        let action = self.actions.get(action_name)?;
        let bound_ctx;
        let eval_ctx = match ctx.record() {
            Some(_) => ctx,
            None => match ctx.get("").or_else(|| self.record_values.get(record_key)) {
                Some(rec) => {
                    bound_ctx = ctx.with_record(rec);
                    &bound_ctx
                }
                None => ctx,
            },
        };
        if !is_action_rendered(action, eval_ctx) || is_action_disabled(action, eval_ctx) {
            return None;
        }
        let method = method_for_namespace(self.namespace.as_deref(), &action.name);
        let key =
            action_key_for_namespace(self.namespace.as_deref(), &action.name, Some(record_key));
        let arguments = vec![Value::String(record_key.to_string())];
        let mut bound = resolve_mode(action, method, key, arguments, eval_ctx)?;
        if let Some(procedure) = action.bound_procedure() {
            bound = bound.procedure(procedure);
        }
        Some(bound)
    }
}

fn is_action_rendered(action: &ResourceAction, ctx: &ClosureCtx<'_>) -> bool {
    action.is_visible_in(ctx)
        && action.action.is_rendered(ctx)
        && action
            .toggle
            .as_ref()
            .is_none_or(|toggle| toggle.is_rendered(ctx))
}

fn is_action_disabled(action: &ResourceAction, ctx: &ClosureCtx<'_>) -> bool {
    action.action.chrome().disabled.get(ctx)
        || action
            .toggle
            .as_ref()
            .is_some_and(|toggle| toggle.chrome().disabled.get(ctx))
}

fn resolve_mode(
    action: &ResourceAction,
    method: String,
    key: String,
    arguments: Vec<Value>,
    ctx: &ClosureCtx<'_>,
) -> Option<BoundRowAction> {
    // 开关自己没写确认时，退回动作上的 `.popconfirm(..)`，不吞掉显式声明的确认。
    if let Some(toggle) = action.toggle.as_ref().filter(|toggle| {
        action.popconfirm.is_none() || toggle.resolve_toggle(ctx).confirm_title.is_some()
    }) {
        let res = toggle.resolve_toggle(ctx);
        return Some(match res.confirm_title {
            Some(title) if res.use_modal => {
                let mut modal = Modal::make(title).color(res.confirm_color);
                if let Some(desc) = res.confirm_description {
                    modal = modal.description(desc);
                }
                if let Some(label) = res.confirm_label {
                    modal = modal.submit_label(label);
                }
                if let Some(label) = res.cancel_label {
                    modal = modal.cancel_label(label);
                }
                BoundRowAction::modal(method, key, modal, arguments)
                    .label(res.label)
                    .color(res.color)
            }
            Some(title) => {
                let mut bound = BoundRowAction::popconfirm(method, key, title, arguments)
                    .confirm_color(res.confirm_color)
                    .placement(res.popconfirm_placement.unwrap_or(OverlayPlacement::Start));
                if let Some(desc) = res.confirm_description {
                    bound = bound.description(desc);
                }
                if let Some(label) = res.confirm_label {
                    bound = bound.confirm_label(label);
                }
                if let Some(label) = res.cancel_label {
                    bound = bound.cancel_label(label);
                }
                bound
            }
            None => BoundRowAction::direct(method, arguments),
        });
    }
    if let Some(pop) = &action.popconfirm {
        let title = pop.resolved_title(ctx);
        let mut bound = BoundRowAction::popconfirm(method, key, title, arguments)
            .placement(pop.placement.unwrap_or(OverlayPlacement::Start));
        if let Some(desc) = &pop.description {
            bound = bound.description(desc.get(ctx));
        }
        if let Some(label) = &pop.confirm_label {
            bound = bound.confirm_label(label.get(ctx));
        }
        if let Some(label) = &pop.cancel_label {
            bound = bound.cancel_label(label.get(ctx));
        }
        let color = match &pop.confirm_color {
            Some(color) => color.get(ctx),
            None => super::builders::confirm_color_for(action.action.chrome().color.get(ctx)),
        };
        return Some(bound.confirm_color(color));
    }
    if let Some(pop) = &action.custom_popconfirm {
        let color = if pop.is_danger(ctx) {
            Color::Danger
        } else {
            Color::Primary
        };
        return Some(
            BoundRowAction::popconfirm(method, key, ctx.sdui("sdui-popconfirm-title"), arguments)
                .confirm_color(color)
                .placement(OverlayPlacement::Start),
        );
    }
    if let Some(modal) = action.effective_modal() {
        let label = action.action.chrome().label_text(ctx);
        let color = action.action.chrome().color.get(ctx);
        return Some(
            BoundRowAction::modal(method, key, modal, arguments)
                .label(label)
                .color(color),
        );
    }
    Some(BoundRowAction::direct(method, arguments))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_action_confirmation_preserves_explicit_prompts_with_or_without_toggle() {
        for toggle in [false, true] {
            for prompt in ["Continue?", "确认操作", "Switch & save"] {
                for color in [Color::Primary, Color::Danger, Color::Warning] {
                    let mut action = ResourceAction::new("enable", ActionScope::Record);
                    if toggle {
                        action = action.toggle("enabled");
                    }
                    let ctx = ClosureCtx::empty();
                    let resolve = |action: &ResourceAction| {
                        resolve_mode(action, "enable".into(), "key".into(), vec![], &ctx)
                            .expect("row action")
                    };
                    assert!(matches!(resolve(&action), BoundRowAction::Direct { .. }));
                    let action = action.popconfirm(prompt).confirm_color(color);
                    let got = match resolve(&action) {
                        BoundRowAction::Popconfirm {
                            title,
                            confirm_color,
                            ..
                        } => Some((title, confirm_color)),
                        _ => None,
                    };
                    assert_eq!(got, Some((prompt.to_owned(), color)), "toggle={toggle}");
                }
            }
        }
    }
}
