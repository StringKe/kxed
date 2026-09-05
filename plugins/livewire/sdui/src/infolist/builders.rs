//! entry builder 宏：自定义 entry 用它生成与内置 entry 完全一致的链式 API，无需逐个手写。

/// 为持有 `entry: Entry` 的类型生成全套通用 builder：label、helper、空值占位、可见性、
/// inline 排版、复制按钮、额外 class 与属性、资源。
#[macro_export]
macro_rules! entry_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.entry.label = Some(label.into_closure());
                self
            }
            pub fn helper_text(mut self, text: impl $crate::IntoClosure<String>) -> Self {
                self.entry.helper_text = Some(text.into_closure());
                self
            }
            /// 取值为空时显示的文字，默认是空串。
            pub fn placeholder(mut self, placeholder: impl $crate::IntoClosure<String>) -> Self {
                self.entry.placeholder = placeholder.into_closure();
                self
            }
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.visible = visible.into_closure();
                self
            }
            /// label 与值排在同一行，默认 label 堆叠在值上方。
            pub fn inline(mut self) -> Self {
                self.entry.inline = $crate::Closure::value(true);
                self
            }
            pub fn inline_if(mut self, inline: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.inline = inline.into_closure();
                self
            }
            /// 值旁边放一个复制按钮，复制的是记录原文而不是格式化后的展示文本。
            pub fn copyable(mut self) -> Self {
                self.entry.copyable = $crate::Closure::value(true);
                self
            }
            pub fn copyable_if(mut self, copyable: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.copyable = copyable.into_closure();
                self
            }
            pub fn copy_label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.entry.copy_label = label.into_closure();
                self
            }
            pub fn class(mut self, classes: impl $crate::IntoClosure<String>) -> Self {
                self.entry.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::IntoClosure<String>,
                value: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.entry
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn style(mut self, style: $crate::Style) -> Self {
                self.entry.assets = std::mem::take(&mut self.entry.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::Script) -> Self {
                self.entry.assets = std::mem::take(&mut self.entry.assets).scripts([script]);
                self
            }
        }
    };
}

pub use crate::entry_builders;
