//! 字段 builder 宏：自定义字段用它们生成与内置字段完全一致的链式 API，无需逐个手写。

mod layout;
mod reactivity;
mod single;
mod state;
mod validation;

/// 为自定义字段一次性生成全套通用 builder：label、helper、校验规则、prefix/suffix、live 绑定、可见性、排版、内容槽位、取值钩子、提交面与资源。要求类型有一个名为 `field` 的 `Field` 成员。
#[macro_export]
macro_rules! field_builders {
    ($type:ty) => {
        impl $crate::sdui::schema::field::AsField for $type {
            fn as_field(&self) -> &$crate::sdui::Field {
                &self.field
            }
        }

        impl $type {
            pub fn label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.label = Some(label.into_closure());
                self
            }
            pub fn hidden_label(mut self) -> Self {
                self.field.hidden_label = $crate::sdui::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.hidden_label = hidden.into_closure();
                self
            }
            pub fn helper_text(mut self, text: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.helper_text = Some(text.into_closure());
                self
            }
            pub fn hint(mut self, hint: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.hint = Some(hint.into_closure());
                self
            }
            pub fn error(mut self, error: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.error = Some(error.into_closure());
                self
            }
            /// 把字段标记为敏感：值不进 page region 的 store 快照，控件也不带 data-livecell-restore，因此重挂时不会被写进 DOM 或回传服务端。
            pub fn sensitive(mut self) -> Self {
                self.field.sensitive = true;
                self
            }
            /// 撤销敏感标记，恢复默认的 store 快照与重挂回传行为。
            pub fn restorable(mut self) -> Self {
                self.field.sensitive = false;
                self
            }
            $crate::sdui::schema::field_api::field_class_builders!();
            $crate::sdui::schema::field_api::field_input_attribute_builders!();
            pub fn extra_attribute(
                mut self,
                name: impl $crate::sdui::IntoClosure<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.field
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn required(mut self) -> Self {
                self.field.required = $crate::sdui::Closure::value(true);
                self
            }
            /// 按另一字段的取值判定必填时写 `.rule(Rule::required_if_equals(other, value))`。
            pub fn required_if(mut self, required: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.required = required.into_closure();
                self
            }
            pub fn disabled(mut self) -> Self {
                self.field.disabled = $crate::sdui::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.disabled = disabled.into_closure();
                self
            }
            /// 只读展示：控件不可编辑，值与 disabled 一样不进提交面；要提交时显式写 `saved(true)` 并在 service 里复核。
            pub fn readonly(mut self) -> Self {
                self.field.readonly = $crate::sdui::Closure::value(true);
                self
            }
            /// 条件只读，提交面规则同 `readonly`。
            pub fn readonly_if(mut self, readonly: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.readonly = readonly.into_closure();
                self
            }
            pub fn placeholder(
                mut self,
                placeholder: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.field.placeholder = Some(placeholder.into_closure());
                self
            }
            pub fn prefix(mut self, prefix: impl $crate::sdui::IntoClosure<String>) -> Self {
                let prefix = prefix.into_closure();
                self.field.prefix = Some($crate::sdui::Closure::new(move |ctx| {
                    let text = prefix.get(ctx);
                    let mut out = String::with_capacity(text.len());
                    $crate::sdui::escape_text_into(&mut out, &text);
                    out
                }));
                self
            }
            pub fn suffix(mut self, suffix: impl $crate::sdui::IntoClosure<String>) -> Self {
                let suffix = suffix.into_closure();
                self.field.suffix = Some($crate::sdui::Closure::new(move |ctx| {
                    let text = suffix.get(ctx);
                    let mut out = String::with_capacity(text.len());
                    $crate::sdui::escape_text_into(&mut out, &text);
                    out
                }));
                self
            }
            pub fn prefix_html(mut self, prefix: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.prefix = Some(prefix.into_closure());
                self
            }
            pub fn suffix_html(mut self, suffix: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.field.suffix = Some(suffix.into_closure());
                self
            }
            $crate::sdui::schema::field_api::field_live_builders!();
            $crate::sdui::schema::field_api::field_reactivity_builders!();
            pub fn inline(mut self) -> Self {
                self.field.inline = $crate::sdui::Closure::value(true);
                self
            }
            pub fn inline_if(mut self, inline: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.inline = inline.into_closure();
                self
            }
            pub fn inline_label(self) -> Self {
                self.inline_label_if(true)
            }
            pub fn inline_label_if(mut self, inline: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.field.inline_label = inline.into_closure();
                self
            }
            $crate::sdui::schema::field_api::field_visibility_builders!();
            $crate::sdui::schema::field_api::field_layout_builders!();
            $crate::sdui::schema::field_api::field_slot_builders!();
            $crate::sdui::schema::field_api::field_validation_builders!();
            $crate::sdui::schema::field_api::field_state_builders!();
            $crate::sdui::schema::state_attrs::field_ui_state_builders!();
            $crate::sdui::schema::field_api::field_alpine_builders!();
            $crate::sdui::schema::field_api::field_asset_builders!();
        }
    };
}

pub use crate::sdui::{
    component_asset_builders, field_alpine_builders, field_asset_builders, field_builders,
    field_class_builders, field_input_attribute_builders, field_layout_builders,
    field_live_builders, field_reactivity_builders, field_slot_builder, field_slot_builders,
    field_state_builders, field_validation_builders, field_visibility_builders,
};
pub use reactivity::IntoFieldDeps;
