//! 字段标签右侧的辅助动作槽位：把 `Action` 挂进 `FieldSlots::after_label`，支持绑定服务端动作与弹窗。

use crate::sdui::actions::Action;
use crate::sdui::schema::{Closure, field::Field};
use crate::sdui::{
    ClosureCtx, HtmlBuffer, PreEscaped, RenderSink, SchemaComponent, SchemaNode, view,
};

struct HintActions {
    prefix: Option<Closure<String>>,
    previous: Option<SchemaNode>,
    actions: Vec<Action>,
}

impl SchemaComponent for HintActions {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(prefix) = &self.prefix {
            sink.buf.push_raw(&prefix.get(ctx));
        } else if let Some(previous) = &self.previous {
            previous.render(ctx, sink);
        }
        let mut buf = HtmlBuffer::new();
        let mut inner = RenderSink::new(&mut buf, sink.assets);
        for action in &self.actions {
            action.render_schema(ctx, &mut inner);
        }
        let content = buf.into_string();
        if !content.is_empty() {
            sink.render(view! {
                <span class="kxed-field-hint-action" data-kxed-hint-action="">
                    {PreEscaped(content.as_str())}
                </span>
            });
        }
    }
}

pub(super) fn attach_hint_action(field: &mut Field, action: Action) {
    attach_hint_actions(field, [action]);
}

pub(super) fn attach_hint_actions(field: &mut Field, actions: impl IntoIterator<Item = Action>) {
    let actions: Vec<Action> = actions.into_iter().collect();
    if actions.is_empty() {
        return;
    }
    let prefix = field.slots.after_label.take();
    let previous = field
        .after_label_component
        .take()
        .filter(|_| prefix.is_none());
    field.after_label_component = Some(SchemaNode::component(HintActions {
        prefix,
        previous,
        actions,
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
