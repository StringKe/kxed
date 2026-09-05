//! 列 builder 宏：自定义列用它们生成与内置列完全一致的链式 API，无需逐个手写。

/// 为持有 `column: Column` 的类型生成全套通用 builder：表头文字、排序、对齐、
/// 可见性、额外 class 与属性、tooltip、空值占位与资源。
#[macro_export]
macro_rules! column_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.column.label = Some(label.into_closure());
                self
            }
            /// 允许按本列排序，排序键就是取值路径。
            pub fn sortable(mut self) -> Self {
                self.column.sortable = true;
                self
            }
            /// 允许排序并改用另一个键，展示路径与排序键不同的列用它。
            pub fn sortable_by(mut self, key: impl Into<String>) -> Self {
                self.column.sort_key = Some(key.into());
                self.column.sortable = true;
                self
            }
            pub fn align(mut self, align: $crate::ColumnAlign) -> Self {
                self.column.align = align;
                self
            }
            pub fn align_center(self) -> Self {
                self.align($crate::ColumnAlign::Center)
            }
            pub fn align_end(self) -> Self {
                self.align($crate::ColumnAlign::End)
            }
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.column.visible = visible.into_closure();
                self
            }
            pub fn class(mut self, classes: impl $crate::IntoClosure<String>) -> Self {
                self.column.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::IntoClosure<String>,
                value: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.column
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn tooltip(mut self, tooltip: impl $crate::IntoClosure<String>) -> Self {
                self.column.tooltip = Some(tooltip.into_closure());
                self
            }
            /// 取值为空时显示的文字，默认是空串。
            pub fn placeholder(mut self, placeholder: impl $crate::IntoClosure<String>) -> Self {
                self.column.placeholder = placeholder.into_closure();
                self
            }
            pub fn style(mut self, style: $crate::Style) -> Self {
                self.column.assets = std::mem::take(&mut self.column.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::Script) -> Self {
                self.column.assets = std::mem::take(&mut self.column.assets).scripts([script]);
                self
            }
        }
    };
}

/// 为展示型列生成 `url` builder，把单元格内容包成链接。可编辑列不用它，
/// 因为一个控件套在链接里点不出编辑。
#[macro_export]
macro_rules! column_link_builders {
    ($type:ty) => {
        impl $type {
            pub fn url(mut self, url: impl $crate::IntoClosure<String>) -> Self {
                self.column.url = Some(url.into_closure());
                self
            }
            pub fn open_in_new_tab(mut self) -> Self {
                self.column.open_in_new_tab = true;
                self
            }
        }
    };
}

/// 为持有 `edit: ColumnEdit` 的可编辑列生成禁用与 debounce builder。
#[macro_export]
macro_rules! column_edit_builders {
    ($type:ty) => {
        impl $type {
            pub fn disabled(mut self) -> Self {
                self.edit.disabled = $crate::Closure::value(true);
                self
            }
            pub fn disabled_if(mut self, disabled: impl $crate::IntoClosure<bool>) -> Self {
                self.edit.disabled = disabled.into_closure();
                self
            }
            pub fn debounce(mut self, milliseconds: u64) -> Self {
                self.edit.debounce = milliseconds;
                self
            }
        }
    };
}

pub use crate::{column_builders, column_edit_builders, column_link_builders};
