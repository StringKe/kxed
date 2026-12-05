//! 字段标签右侧的辅助动作槽位：把 `Action` 挂进 `FieldSlots::after_label`，支持绑定服务端动作与弹窗。

use crate::sdui::actions::Action;
use crate::sdui::schema::{field::Field, Closure};
use crate::sdui::{Html, HtmlSpan, ToHtml};

pub(super) fn attach_hint_action(field: &mut Field, action: Action) {
    attach_hint_actions(field, [action]);
}

pub(super) fn attach_hint_actions(field: &mut Field, actions: impl IntoIterator<Item = Action>) {
    let actions: Vec<Action> = actions.into_iter().collect();
    if actions.is_empty() {
        return;
    }
    let previous = field.slots.after_label.take();
    field.slots.after_label = Some(Closure::new(move |ctx| {
        let mut parts = Vec::new();
        if let Some(prev) = &previous {
            parts.push(prev.get(ctx));
        }
        let rendered: Vec<Html> = actions
            .iter()
            .map(|action| action.render_with_context(ctx))
            .filter(|html| !html.rendered().is_empty())
            .collect();
        if !rendered.is_empty() {
            parts.push(
                HtmlSpan::new()
                    .class("kxed-field-hint-action")
                    .data("kxed-hint-action", "")
                    .children(rendered)
                    .to_html(),
            );
        }
        Html::fragment(parts)
    }));
}

macro_rules! field_hint_action_builders {
    ($($field:ty),+ $(,)?) => {$(
        impl $field {
            /// 在字段标签右侧挂载辅助动作（如「一键翻译」「生成随机值」），可绑定服务端 Action。
            pub fn hint_action(mut self, action: $crate::sdui::actions::Action) -> Self {
                $crate::sdui::fields::hint_action::attach_hint_action(&mut self.field, action);
                self
            }

            /// 在字段标签右侧挂载一组辅助动作。
            pub fn hint_actions(
                mut self,
                actions: impl IntoIterator<Item = $crate::sdui::actions::Action>,
            ) -> Self {
                $crate::sdui::fields::hint_action::attach_hint_actions(&mut self.field, actions);
                self
            }
        }
    )+};
}

pub(super) use field_hint_action_builders;
