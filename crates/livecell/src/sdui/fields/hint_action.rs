//! 字段标签右侧的辅助动作槽位：把 `Action` 挂进 `FieldSlots::after_label`，支持绑定服务端动作与弹窗。

use crate::sdui::actions::Action;
use crate::sdui::schema::{field::Field, Closure};
use crate::sdui::{render_to_string, write_el, AttrBag, AttrBagExt, SchemaComponentExt};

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
        let mut out = String::new();
        if let Some(prev) = &previous {
            out.push_str(&prev.get(ctx));
        }
        let rendered: Vec<String> = actions
            .iter()
            .map(|action| action.render_schema_to_string(ctx))
            .filter(|html| !html.is_empty())
            .collect();
        if !rendered.is_empty() {
            let attrs = AttrBag::new()
                .class("kxed-field-hint-action")
                .data("kxed-hint-action", "");
            out.push_str(&render_to_string(|sink| {
                write_el(sink, "span", &attrs, |s| {
                    for fragment in &rendered {
                        s.buf.push_raw(fragment);
                    }
                });
            }));
        }
        out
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
