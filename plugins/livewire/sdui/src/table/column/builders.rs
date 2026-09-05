//! 列 builder 宏：自定义列用它们生成与内置列完全一致的链式 API，无需逐个手写。

/// 为持有 `column: Column` 的类型生成全套通用 builder：表头文字、排序、搜索、对齐、宽度、
/// 可见性与列切换、说明文字、汇总、额外 class 与属性、tooltip、空值占位与资源。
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
            /// 在表头下方给本列一个独立搜索框，搜索词进 URL 的 `<表>_s_<键>`。
            pub fn searchable(mut self) -> Self {
                self.column.searchable = true;
                self
            }
            pub fn searchable_by(mut self, key: impl Into<String>) -> Self {
                self.column.search_key = Some(key.into());
                self.column.searchable = true;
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
            /// 列宽，写成 CSS 长度。只放行数字加单位与纯字母关键字，其余取值被忽略。
            pub fn width(mut self, width: impl Into<String>) -> Self {
                self.column.width = Some(width.into());
                self
            }
            /// 本列吃掉剩余宽度。
            pub fn grow(mut self) -> Self {
                self.column.grow = true;
                self
            }
            /// 允许单元格内容换行，默认单行不折。
            pub fn wrap(mut self) -> Self {
                self.column.wrap = true;
                self
            }
            /// 本列是否出现。求值上下文是表级而不是行级，闭包里读不到任何一条记录。
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.column.visible = visible.into_closure();
                self
            }
            /// 允许用户自行切换本列显示与否，勾选状态进 URL 的 `<表>_cols`。
            pub fn toggleable(mut self) -> Self {
                self.column.toggleable = true;
                self
            }
            /// 允许切换，且默认收起。
            pub fn toggleable_hidden(mut self) -> Self {
                self.column.toggleable = true;
                self.column.toggled_hidden = true;
                self
            }
            /// 单元格取值上方的说明文字。
            pub fn description_above(
                mut self,
                description: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.column.description_above = Some(description.into_closure());
                self
            }
            /// 单元格取值下方的说明文字。
            pub fn description_below(
                mut self,
                description: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.column.description_below = Some(description.into_closure());
                self
            }
            /// 在汇总行里显示本列的汇总值。值由 `RecordPage::with_summaries` 提供，
            /// 列只负责渲染，不负责计算。
            pub fn summarize(mut self) -> Self {
                let name = self.column.name.clone();
                self.column.summary = Some($crate::Closure::new(move |ctx| {
                    $crate::cell_text(ctx.get(&name))
                }));
                self
            }
            /// 自定义汇总文本。闭包的求值根是汇总值映射，按列名取值。
            pub fn summarize_using(mut self, text: impl $crate::IntoClosure<String>) -> Self {
                self.column.summary = Some(text.into_closure());
                self
            }
            /// 汇总值前面的说明，例如 `Total`。
            pub fn summary_label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.column.summary_label = Some(label.into_closure());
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
            /// 只写到 `<th>` 上的额外属性。
            pub fn extra_header_attribute(
                mut self,
                name: impl $crate::IntoClosure<String>,
                value: impl $crate::IntoClosure<String>,
            ) -> Self {
                self.column
                    .extra_header_attributes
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
            /// 本列不跟随整行点击行为。
            pub fn without_record_link(mut self) -> Self {
                self.column.record_link = false;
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
