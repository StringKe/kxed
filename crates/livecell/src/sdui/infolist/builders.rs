//! entry builder 宏：自定义 entry 用它生成与内置 entry 完全一致的链式 API，无需逐个手写。

/// 除 `icon` 与 `color` 之外的全套通用 builder。值本身就是图标或颜色的 entry 用它，自己的 `icon`/`color` 映射 API 因此不会与通用装饰重名。
#[macro_export]
macro_rules! entry_common_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.label = Some(label.into_closure());
                self
            }
            /// label 只做视觉隐藏：`<dl>` 要求每个 dd 都有配对的 dt，删掉它会破坏定义列表。
            pub fn hidden_label(mut self) -> Self {
                self.entry.hidden_label = $crate::sdui::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.entry.hidden_label = hidden.into_closure();
                self
            }
            /// 显示在 label 行尾的次要提示文字，与表单 `Field::hint` 对齐。
            pub fn hint(mut self, hint: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.hint = Some(hint.into_closure());
                self
            }
            pub fn helper_text(mut self, text: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.helper_text = Some(text.into_closure());
                self
            }
            /// 取值为空时显示的文字，默认是空串。
            pub fn placeholder(
                mut self,
                placeholder: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.entry.placeholder = placeholder.into_closure();
                self
            }
            /// 取值缺席或为 null 时的回退值。与 placeholder 不同，它继续参与格式化、截断与 badge。
            pub fn default(
                mut self,
                value: impl $crate::sdui::IntoClosure<$crate::sdui::infolist::EntryDefault>,
            ) -> Self {
                self.entry.default = Some(value.into_closure());
                self
            }
            /// 悬停提示。它渲染成 entry 的浮层子节点，由主题在 hover 与 focus 时显示。
            pub fn tooltip(mut self, tooltip: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.tooltip = Some(tooltip.into_closure());
                self
            }
            /// 把值包成链接。地址过 `is_safe_href` 白名单，被拒时只渲染值本身。
            pub fn url(mut self, url: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.url = Some(url.into_closure());
                self
            }
            pub fn open_in_new_tab(mut self) -> Self {
                self.entry.open_in_new_tab = true;
                self
            }
            /// 在 `RepeatableEntry` 的明细表里做主列：整行链接落在这里，窄屏卡片也拿它做标题；没有列标它时取第一列。与表格列的 `record_title` 同义，别处不起作用。
            pub fn record_title(mut self) -> Self {
                self.entry.record_title = true;
                self
            }
            pub fn visible(mut self, visible: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.entry.visible = visible.into_closure();
                self
            }
            /// `visible` 的反向糖，条件成立时整条 entry 不渲染。
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::sdui::IntoClosure<bool>) -> Self {
                let hidden = hidden.into_closure();
                self.entry.visible = $crate::sdui::Closure::new(move |ctx| !hidden.get(ctx));
                self
            }
            /// label 与值排在同一行，默认 label 堆叠在值上方。
            pub fn inline(mut self) -> Self {
                self.entry.inline = $crate::sdui::Closure::value(true);
                self
            }
            pub fn inline_if(mut self, inline: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.entry.inline = inline.into_closure();
                self
            }
            /// 值旁边放一个复制按钮，复制的是记录原文而不是格式化后的展示文本。
            pub fn copyable(mut self) -> Self {
                self.entry.copyable = $crate::sdui::Closure::value(true);
                self
            }
            pub fn copyable_if(mut self, copyable: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.entry.copyable = copyable.into_closure();
                self
            }
            pub fn copy_label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.copy_label = label.into_closure();
                self
            }
            /// 值渲染成 badge 药丸形态。
            pub fn badge(mut self) -> Self {
                self.entry.badge = $crate::sdui::Closure::value(true);
                self
            }
            pub fn badge_if(mut self, badge: impl $crate::sdui::IntoClosure<bool>) -> Self {
                self.entry.badge = badge.into_closure();
                self
            }
            pub fn align(mut self, align: $crate::sdui::infolist::EntryAlign) -> Self {
                self.entry.align = align;
                self
            }
            pub fn align_center(self) -> Self {
                self.align($crate::sdui::infolist::EntryAlign::Center)
            }
            pub fn align_end(self) -> Self {
                self.align($crate::sdui::infolist::EntryAlign::End)
            }
            /// 基准跨列数，48rem 起生效；更窄的容器本来就只有一列，跨列只会挤出隐式列。
            pub fn column_span(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
                self.entry.column_span.full = None;
                self.entry.column_span.base = Some(span.into_closure());
                self
            }
            pub fn column_span_sm(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
                self.entry.column_span.full = None;
                self.entry.column_span.small = Some(span.into_closure());
                self
            }
            pub fn column_span_md(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
                self.entry.column_span.full = None;
                self.entry.column_span.medium = Some(span.into_closure());
                self
            }
            pub fn column_span_lg(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
                self.entry.column_span.full = None;
                self.entry.column_span.large = Some(span.into_closure());
                self
            }
            /// 占满父级栅格整行（`grid-column: 1 / -1`），在任意列数与断点下均不产生隐式轨道。
            pub fn column_span_full(self) -> Self {
                self.column_span_full_if(true)
            }
            pub fn column_span_full_if(
                mut self,
                full: impl $crate::sdui::IntoClosure<bool>,
            ) -> Self {
                self.entry.column_span.full = Some(full.into_closure());
                self
            }
            pub fn text_size(mut self, size: $crate::sdui::Size) -> Self {
                self.entry.text_size = size;
                self
            }
            pub fn weight(mut self, weight: $crate::sdui::infolist::EntryWeight) -> Self {
                self.entry.weight = weight;
                self
            }
            $crate::sdui::entry_slot_builders!();
            pub fn class(mut self, classes: impl $crate::sdui::IntoClosure<String>) -> Self {
                self.entry.extra_classes.push(classes.into_closure());
                self
            }
            pub fn extra_attribute(
                mut self,
                name: impl $crate::sdui::IntoClosure<String>,
                value: impl $crate::sdui::IntoClosure<String>,
            ) -> Self {
                self.entry
                    .extra_attributes
                    .push((name.into_closure(), value.into_closure()));
                self
            }
            pub fn style(mut self, style: $crate::sdui::Style) -> Self {
                self.entry.assets = std::mem::take(&mut self.entry.assets).styles([style]);
                self
            }
            pub fn script(mut self, script: $crate::sdui::Script) -> Self {
                self.entry.assets = std::mem::take(&mut self.entry.assets).scripts([script]);
                self
            }
            /// 就近声明本条目格式化或条件渲染额外依赖的记录字段路径（支持点分路径），自动纳入详情默认投影。
            pub fn needs_fields<I, S>(mut self, fields: I) -> Self
            where
                I: IntoIterator<Item = S>,
                S: Into<String>,
            {
                self.entry
                    .extra_fields
                    .extend(fields.into_iter().map(Into::into));
                self
            }
        }
    };
}

/// 八个内容槽的 builder，label 与值各有一整套。槽位都是 `<div>`，before 与 after 的行内排布由 `.kxed-slot-*` 样式决定；要求类型有一个名为 `entry` 的成员。
#[macro_export]
macro_rules! entry_slot_builders {
    () => {
        $crate::sdui::infolist::entry_slot_builder!(above_label);
        $crate::sdui::infolist::entry_slot_builder!(before_label);
        $crate::sdui::infolist::entry_slot_builder!(after_label);
        $crate::sdui::infolist::entry_slot_builder!(below_label);
        $crate::sdui::infolist::entry_slot_builder!(above_content);
        $crate::sdui::infolist::entry_slot_builder!(before_content);
        $crate::sdui::infolist::entry_slot_builder!(after_content);
        $crate::sdui::infolist::entry_slot_builder!(below_content);
    };
}

/// 单个内容槽的 builder，`entry_slot_builders!` 用它批量展开。
#[macro_export]
macro_rules! entry_slot_builder {
    ($slot:ident) => {
        pub fn $slot<M>(mut self, content: impl $crate::sdui::IntoSchemaSlot<M>) -> Self {
            self.entry.slots.$slot = Some(content.into_schema_slot());
            self
        }
    };
}

/// 为持有 `entry: Entry` 的类型生成全套通用 builder。
#[macro_export]
macro_rules! entry_builders {
    ($type:ty) => {
        $crate::sdui::entry_common_builders!($type);
        impl $type {
            /// 值旁边的装饰图标。schema 层不自带图标集，图标由产品提供。
            pub fn icon(
                mut self,
                icon: impl $crate::sdui::IntoClosure<$crate::sdui::PreEscaped<String>>,
            ) -> Self {
                self.entry.icon = Some(icon.into_closure());
                self
            }
            pub fn icon_position(mut self, position: $crate::sdui::infolist::IconPosition) -> Self {
                self.entry.icon_position = position;
                self
            }
            pub fn icon_after(self) -> Self {
                self.icon_position($crate::sdui::infolist::IconPosition::After)
            }
            /// 值的语义色，映射到主题的颜色变量。
            pub fn color(
                mut self,
                color: impl $crate::sdui::IntoClosure<$crate::sdui::Color>,
            ) -> Self {
                self.entry.color = Some(color.into_closure());
                self
            }
        }
    };
}

pub use crate::sdui::{
    entry_builders, entry_common_builders, entry_slot_builder, entry_slot_builders,
};
