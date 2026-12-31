//! 列 builder 宏：自定义列用它们生成与内置列完全一致的链式 API，无需逐个手写。

mod interactive;

/// 除 `icon`、`color` 与 `text_size` 之外的全套通用 builder。取值本身就是图标、颜色或图片的列用它，自己的映射 API 因此不会与通用装饰重名。
#[macro_export]
macro_rules! column_common_builders {
    ($type:ty) => {
        $crate::sdui::column_common_builders!($type, custom_summarize);
        impl $type {
            /// 在汇总行里显示本列的汇总值。值由 `RecordPage::with_summaries` 提供，列只负责渲染，不负责计算。
            pub fn summarize(mut self) -> Self {
                let name = self.column.name.clone();
                self.column.summary = Some($crate::sdui::Closure::new(move |ctx| {
                    $crate::sdui::cell_text(ctx.get(&name))
                }));
                self
            }
        }
    };
    ($type:ty, custom_summarize) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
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
            pub fn align(mut self, align: $crate::sdui::ColumnAlign) -> Self {
                self.column.align = align;
                self
            }
            pub fn align_center(self) -> Self {
                self.align($crate::sdui::ColumnAlign::Center)
            }
            pub fn align_end(self) -> Self {
                self.align($crate::sdui::ColumnAlign::End)
            }
            /// 列宽，写成 CSS 长度。只放行数字加单位与纯字母关键字，其余取值被忽略。
            pub fn width(mut self, width: impl Into<String>) -> Self {
                self.column.width = Some(width.into());
                self
            }
            /// 最小列宽，写成 CSS 长度，规则同 `width`。主列用它撑住可读宽度：表格被窄屏挤压时，内容列不会缩到两三个字一行，宁可整表横向滚动。
            pub fn min_width(mut self, width: impl Into<String>) -> Self {
                self.column.min_width = Some(width.into());
                self
            }
            /// 窄屏（36rem 以下）不显示本列。次要信息列用它，手机上只留主列与操作，不必横向滚动才能看到操作；宽度够时整列照常显示。
            pub fn hidden_on_narrow(mut self) -> Self {
                self.column.narrow_hidden = true;
                self
            }
            /// 本列占满剩余宽度。
            pub fn grow(mut self) -> Self {
                self.column.grow = true;
                self
            }
            /// 单元格内容按列宽换行，长词在任意位置断开。这是缺省行为，用来撤销 `nowrap`。
            pub fn wrap(mut self) -> Self {
                self.column.wrap = true;
                self.column.nowrap = false;
                self.column.truncate = false;
                self
            }
            /// 单行显示，按列实际分到的宽度用省略号截断，悬停给记录原文。撤销 `wrap`。
            pub fn truncate(mut self) -> Self {
                self.column.truncate = true;
                self.column.wrap = false;
                self.column.assets = std::mem::take(&mut self.column.assets)
                    .styles([$crate::sdui::table::column::column_style()]);
                self
            }
            /// 单元格内容保持一行不折，用于编号这类断开就认不出的唯一识别信息；放不下时表格横向滚动。
            pub fn nowrap(mut self) -> Self {
                self.column.nowrap = true;
                self.column.wrap = false;
                self
            }
            /// 允许表头拖拽调整列宽（默认开启）。
            pub fn resizable(mut self) -> Self {
                self.column.resizable = true;
                self
            }
            /// 关闭本列表头拖拽调宽手柄。
            pub fn without_resizable(mut self) -> Self {
                self.column.resizable = false;
                self
            }
            /// 横向滚动时本列贴在起始侧。多列固定按 `width` 累加偏移。
            pub fn fixed_start(mut self) -> Self {
                self.column.fixed = Some($crate::sdui::ColumnFixed::Start);
                self
            }
            /// 横向滚动时本列贴在末尾侧。
            pub fn fixed_end(mut self) -> Self {
                self.column.fixed = Some($crate::sdui::ColumnFixed::End);
                self
            }
            /// 本列是否出现。求值上下文是表级而不是行级，闭包里读不到任何一条记录。
            pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.column.visible = visible.into_closure();
                self
            }
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                let hidden = hidden.into_closure();
                self.column.visible = $crate::sdui::Closure::new(move |ctx| !hidden.get(ctx));
                self
            }
            /// 本列必须常显：列设置里不给勾选框，用户的显隐选择（URL 的 `<表>_cols`）对它无效。
            pub fn always_visible(mut self) -> Self {
                self.column.always_visible = true;
                self
            }
            /// 用户没动过列设置时默认收起，列设置里仍可勾选显示。
            pub fn hidden_by_default(mut self) -> Self {
                self.column.hidden_by_default = true;
                self
            }
            /// 单元格取值上方的说明文字。
            pub fn description_above(
                mut self,
                description: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column.description_above = Some(description.into_closure());
                self
            }
            /// 单元格取值下方的说明文字。
            pub fn description_below(
                mut self,
                description: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column.description_below = Some(description.into_closure());
                self
            }
            /// 单元格上下的说明文字用等宽字，适合 slug、编码一类副标识。
            pub fn description_monospace(mut self) -> Self {
                self.column.description_monospace = true;
                self
            }
            /// 自定义汇总文本。闭包的求值根是汇总值映射，按列名取值。
            pub fn summarize_with(mut self, text: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.summary = Some(text.into_closure());
                self.column.summary_parts = None;
                self
            }
            /// 汇总值前面的说明，例如 `Total`。
            pub fn summary_label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.summary_label = Some(label.into_closure());
                self
            }
            pub fn class(mut self, classes: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::sdui::IntoClosure<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            /// 只写到 `<th>` 上的额外属性。
            pub fn extra_header_attribute(
                mut self,
                name: impl $crate::sdui::IntoClosure<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column
                    .extra_header_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            /// 悬停提示，写成 `<td>` 的 title。它优先于截断列自动补上的全文提示。
            pub fn tooltip(mut self, tooltip: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.column.tooltip = Some(tooltip.into_closure());
                self
            }
            /// 取值为空时显示的文字，默认是空串。占位文本不参与截断与前后缀。
            pub fn placeholder(
                mut self,
                placeholder: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.column.placeholder = placeholder.into_closure();
                self
            }
            $crate::sdui::column_text_builders!();
            /// 本列做标题列：整行点击行为（`record_url` / `record_action`）落在这里，窄屏卡片也拿它做标题。
            /// 首列是徽标、状态这类辅助列、主标识在后面时用它；没有列标它时取第一个未被 `hidden_on_narrow` 收起的列。
            pub fn record_title(mut self) -> Self {
                self.column.record_title = true;
                self
            }
            /// 本列不跟随整行点击行为。
            pub fn without_record_link(mut self) -> Self {
                self.column.record_link = false;
                self
            }
            pub fn style(mut self, style: $crate::sdui::Style) -> Self {
                self.column.assets = std::mem::take(&mut self.column.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::sdui::Script) -> Self {
                self.column.assets = std::mem::take(&mut self.column.assets).scripts([script]);
                self
            }
        }
    };
}

/// 为持有 `column: Column` 的类型生成全套通用 builder。
#[macro_export]
macro_rules! column_builders {
    ($type:ty) => {
        $crate::sdui::column_common_builders!($type);
        $crate::sdui::column_builders!(@decorations $type);
    };
    ($type:ty, custom_summarize) => {
        $crate::sdui::column_common_builders!($type, custom_summarize);
        $crate::sdui::column_builders!(@decorations $type);
    };
    (@decorations $type:ty) => {
        impl $type {
            /// 取值旁边的装饰图标。schema 层不自带图标集，图标由产品提供。
            pub fn icon(
                mut self,
                icon: impl $crate::sdui::IntoClosure<$crate::sdui::PreEscaped<String>>,
            ) -> Self {
                self.column.icon = Some(icon.into_closure());
                self.column.assets = std::mem::take(&mut self.column.assets)
                    .styles([$crate::sdui::table::column::column_style()]);
                self
            }
            pub fn icon_position(mut self, position: $crate::sdui::IconPosition) -> Self {
                self.column.icon_position = position;
                self
            }
            pub fn icon_after(self) -> Self {
                self.icon_position($crate::sdui::IconPosition::After)
            }
            /// 单元格的语义色。它写在 `<td>` 上，单元格里读 `--kxed-role-*` 的装饰一并跟随。
            pub fn color(
                mut self,
                color: impl $crate::sdui::IntoClosure<$crate::sdui::Color>,
            ) -> Self {
                self.column.color = Some(color.into_closure());
                self
            }
            pub fn text_size(mut self, size: $crate::sdui::Size) -> Self {
                self.column.text_size = size;
                self
            }
            pub fn weight(mut self, weight: $crate::sdui::infolist::EntryWeight) -> Self {
                self.column.weight = weight;
                self
            }
        }
    };
}

pub use crate::sdui::{
    column_builders, column_common_builders, column_edit_builders, column_link_builders,
    column_text_builders,
};
