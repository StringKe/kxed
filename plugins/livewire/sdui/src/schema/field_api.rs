//! 字段 builder 宏：自定义字段用它们生成与内置字段完全一致的链式 API，无需逐个手写。

/// 为持有 `field: Field` 的类型生成 `class` builder，追加控件的额外 class。
/// `field_builders!` 已经包含它，只有自建 builder 集合的字段才单独调用。
#[macro_export]
macro_rules! field_class_builders {
    () => {
        pub fn class(mut self, classes: impl $crate::IntoClosure<String>) -> Self {
            self.field.extra_classes.push(classes.into_closure());
            self
        }
    };
}

/// 生成 `extra_input_attribute` builder，把任意属性写到控件元素而不是 wrapper 上。
#[macro_export]
macro_rules! field_input_attribute_builders {
    () => {
        pub fn extra_input_attribute(
            mut self,
            name: impl $crate::IntoClosure<String>,
            value: impl $crate::IntoClosure<String>,
        ) -> Self {
            self.field
                .extra_input_attributes
                .push((name.into_closure(), value.into_closure()));
            self
        }
    };
}

/// 生成 `live`、`live_with` 与 `debounce` builder，声明字段值变化时回传服务端的时机。
#[macro_export]
macro_rules! field_live_builders {
    () => {
        pub fn live(mut self) -> Self {
            self.field.live = Some($crate::LiveBinding::input());
            self
        }
        pub fn live_with(mut self, binding: $crate::LiveBinding) -> Self {
            self.field.debounce = $crate::Closure::value(binding.debounce_ms());
            self.field.live = Some(binding);
            self
        }
        pub fn debounce(mut self, milliseconds: impl $crate::IntoClosure<u64>) -> Self {
            self.field.debounce = milliseconds.into_closure();
            self
        }
    };
}

/// 生成 `visible` builder，让字段按运行期条件整体隐藏。
#[macro_export]
macro_rules! field_visibility_builders {
    () => {
        pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
            self.field.visible = visible.into_closure();
            self
        }
    };
}

/// 生成 `alpine` builder，向控件写入 Alpine 指令与表达式。
#[macro_export]
macro_rules! field_alpine_builders {
    () => {
        pub fn alpine(
            mut self,
            directive: impl $crate::IntoClosure<String>,
            expression: impl $crate::IntoClosure<String>,
        ) -> Self {
            self.field
                .alpine
                .push((directive.into_closure(), expression.into_closure()));
            self
        }
    };
}

/// 生成字段级 `style` 与 `script` builder，资源随字段 HTML 一起收集。
#[macro_export]
macro_rules! field_asset_builders {
    () => {
        pub fn style(mut self, style: $crate::Style) -> Self {
            self.field.assets = std::mem::take(&mut self.field.assets).styles([style]);
            self
        }
        pub fn script(mut self, script: $crate::Script) -> Self {
            self.field.assets = std::mem::take(&mut self.field.assets).scripts([script]);
            self
        }
    };
}

/// 生成 `style` 与 `script` builder，供不持有 `Field` 的布局与动作组件复用；
/// 参数是该类型里 `Assets` 成员的字段名。
#[macro_export]
macro_rules! component_asset_builders {
    ($assets:ident) => {
        pub fn style(mut self, style: $crate::Style) -> Self {
            self.$assets = std::mem::take(&mut self.$assets).styles([style]);
            self
        }
        pub fn script(mut self, script: $crate::Script) -> Self {
            self.$assets = std::mem::take(&mut self.$assets).scripts([script]);
            self
        }
    };
}

/// 为自定义字段一次性生成全套通用 builder：label、helper、校验、prefix/suffix、
/// live 绑定、可见性、Alpine 与资源。要求类型有一个名为 `field` 的 `Field` 成员。
#[macro_export]
macro_rules! field_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.field.label = Some(label.into_closure());
                self
            }
            pub fn hidden_label(mut self) -> Self {
                self.field.hidden_label = $crate::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                self.field.hidden_label = hidden.into_closure();
                self
            }
            pub fn helper_text(mut self, text: impl $crate::IntoClosure<String>) -> Self {
                self.field.helper_text = Some(text.into_closure());
                self
            }
            pub fn hint(mut self, hint: impl $crate::IntoClosure<String>) -> Self {
                self.field.hint = Some(hint.into_closure());
                self
            }
            pub fn error(mut self, error: impl $crate::IntoClosure<String>) -> Self {
                self.field.error = Some(error.into_closure());
                self
            }
            /// 把字段标记为敏感：值不进 page root 的 store 快照，控件也不带
            /// data-livewire-restore，因此重挂时不会被写进 DOM 或回传服务端。
            pub fn sensitive(mut self) -> Self {
                self.field.sensitive = true;
                self
            }
            /// 撤销敏感标记，恢复默认的 store 快照与重挂回传行为。
            pub fn restorable(mut self) -> Self {
                self.field.sensitive = false;
                self
            }
            $crate::schema::field_api::field_class_builders!();
            $crate::schema::field_api::field_input_attribute_builders!();
            pub fn extra_attribute(
                mut self,
                name: impl $crate::IntoClosure<String>,
                value: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.field
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn required(mut self) -> Self {
                self.field.required = $crate::Closure::value(true);
                self
            }
            pub fn required_if(mut self, required: impl $crate::IntoClosure<bool>) -> Self {
                self.field.required = required.into_closure();
                self
            }
            pub fn disabled(mut self) -> Self {
                self.field.disabled = $crate::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::IntoClosure<bool>) -> Self {
                self.field.disabled = disabled.into_closure();
                self
            }
            pub fn readonly(mut self) -> Self {
                self.field.readonly = $crate::Closure::value(true);
                self
            }
            pub fn readonly_if(mut self, readonly: impl $crate::IntoClosure<bool>) -> Self {
                self.field.readonly = readonly.into_closure();
                self
            }
            pub fn placeholder(mut self, placeholder: impl $crate::IntoClosure<String>) -> Self {
                self.field.placeholder = Some(placeholder.into_closure());
                self
            }
            pub fn prefix(mut self, prefix: impl $crate::IntoClosure<String>) -> Self {
                let prefix = prefix.into_closure();
                self.field.prefix = Some($crate::Closure::new(move |ctx| {
                    let text = prefix.get(ctx);
                    $crate::Html::text(&text)
                }));
                self
            }
            pub fn suffix(mut self, suffix: impl $crate::IntoClosure<String>) -> Self {
                let suffix = suffix.into_closure();
                self.field.suffix = Some($crate::Closure::new(move |ctx| {
                    let text = suffix.get(ctx);
                    $crate::Html::text(&text)
                }));
                self
            }
            pub fn prefix_html(mut self, prefix: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.field.prefix = Some(prefix.into_closure());
                self
            }
            pub fn suffix_html(mut self, suffix: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.field.suffix = Some(suffix.into_closure());
                self
            }
            $crate::schema::field_api::field_live_builders!();
            pub fn inline(mut self) -> Self {
                self.field.inline = $crate::Closure::value(true);
                self
            }
            pub fn inline_if(mut self, inline: impl $crate::IntoClosure<bool>) -> Self {
                self.field.inline = inline.into_closure();
                self
            }
            $crate::schema::field_api::field_visibility_builders!();
            $crate::schema::field_api::field_alpine_builders!();
            $crate::schema::field_api::field_asset_builders!();
        }
    };
}

pub use crate::{
    component_asset_builders, field_alpine_builders, field_asset_builders, field_builders,
    field_class_builders, field_input_attribute_builders, field_live_builders,
    field_visibility_builders,
};
