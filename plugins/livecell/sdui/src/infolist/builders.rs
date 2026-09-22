//! entry builder 宏：自定义 entry 用它生成与内置 entry 完全一致的链式 API，无需逐个手写。

/// 除 `icon` 与 `color` 之外的全套通用 builder。值本身就是图标或颜色的 entry 用它，
/// 自己的 `icon`/`color` 映射 API 因此不会与通用装饰重名。
#[macro_export]
macro_rules! entry_common_builders {
    ($type:ty) => {
        impl $type {
            pub fn label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
                self.entry.label = Some(label.into_closure());
                self
            }
            /// label 只做视觉隐藏：`<dl>` 要求每个 dd 都有配对的 dt，删掉它会破坏定义列表。
            pub fn hidden_label(mut self) -> Self {
                self.entry.hidden_label = $crate::Closure::value(true);
                self
            }
            pub fn hidden_label_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.hidden_label = hidden.into_closure();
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
            /// 取值缺席或为 null 时的回退值。与 placeholder 不同，它继续参与格式化、截断与 badge。
            pub fn default(
                mut self,
                value: impl $crate::IntoClosure<$crate::infolist::EntryDefault>,
            ) -> Self {
                self.entry.default = Some(value.into_closure());
                self
            }
            /// 悬停提示。它渲染成 entry 的浮层子节点，由主题在 hover 与 focus 时显示。
            pub fn tooltip(mut self, tooltip: impl $crate::IntoClosure<String>) -> Self {
                self.entry.tooltip = Some(tooltip.into_closure());
                self
            }
            /// 把值包成链接。地址过 `safe_href` 白名单，被拒时只渲染值本身。
            pub fn url(mut self, url: impl $crate::IntoClosure<String>) -> Self {
                self.entry.url = Some(url.into_closure());
                self
            }
            pub fn open_in_new_tab(mut self) -> Self {
                self.entry.open_in_new_tab = true;
                self
            }
            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.visible = visible.into_closure();
                self
            }
            /// `visible` 的反向糖，条件成立时整条 entry 不渲染。
            pub fn hidden(self) -> Self {
                self.hidden_if(true)
            }
            pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
                let hidden = hidden.into_closure();
                self.entry.visible = $crate::Closure::new(move |ctx| !hidden.get(ctx));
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
            /// 值渲染成 badge 药丸形态。
            pub fn badge(mut self) -> Self {
                self.entry.badge = $crate::Closure::value(true);
                self
            }
            pub fn badge_if(mut self, badge: impl $crate::IntoClosure<bool>) -> Self {
                self.entry.badge = badge.into_closure();
                self
            }
            pub fn align(mut self, align: $crate::infolist::EntryAlign) -> Self {
                self.entry.align = align;
                self
            }
            pub fn align_center(self) -> Self {
                self.align($crate::infolist::EntryAlign::Center)
            }
            pub fn align_end(self) -> Self {
                self.align($crate::infolist::EntryAlign::End)
            }
            /// 基准跨列数，30rem 起生效；更窄的容器本来就只有一列，跨列只会挤出隐式列。
            pub fn column_span(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
                self.entry.column_span.base = Some(span.into_closure());
                self
            }
            pub fn column_span_sm(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
                self.entry.column_span.small = Some(span.into_closure());
                self
            }
            pub fn column_span_md(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
                self.entry.column_span.medium = Some(span.into_closure());
                self
            }
            pub fn column_span_lg(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
                self.entry.column_span.large = Some(span.into_closure());
                self
            }
            pub fn size(mut self, size: $crate::infolist::EntrySize) -> Self {
                self.entry.size = size;
                self
            }
            pub fn weight(mut self, weight: $crate::infolist::EntryWeight) -> Self {
                self.entry.weight = weight;
                self
            }
            $crate::entry_slot_builders!();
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

/// 八个内容槽的 builder，label 与值各有一整套。槽位都是 `<div>`，
/// before 与 after 的行内排布由 `.kxed-slot-*` 样式决定。要求类型有一个名为 `entry` 的成员。
#[macro_export]
macro_rules! entry_slot_builders {
    () => {
        $crate::infolist::entry_slot_builder!(above_label);
        $crate::infolist::entry_slot_builder!(before_label);
        $crate::infolist::entry_slot_builder!(after_label);
        $crate::infolist::entry_slot_builder!(below_label);
        $crate::infolist::entry_slot_builder!(above_content);
        $crate::infolist::entry_slot_builder!(before_content);
        $crate::infolist::entry_slot_builder!(after_content);
        $crate::infolist::entry_slot_builder!(below_content);
    };
}

/// 单个内容槽的 builder，`entry_slot_builders!` 用它批量展开。
#[macro_export]
macro_rules! entry_slot_builder {
    ($slot:ident) => {
        pub fn $slot(mut self, content: impl $crate::IntoClosure<$crate::Html>) -> Self {
            self.entry.slots.$slot = Some(content.into_closure());
            self
        }
    };
}

/// 为持有 `entry: Entry` 的类型生成全套通用 builder。
#[macro_export]
macro_rules! entry_builders {
    ($type:ty) => {
        $crate::entry_common_builders!($type);
        impl $type {
            /// 值旁边的装饰图标。schema 层不自带图标集，图标由产品提供。
            pub fn icon(mut self, icon: impl $crate::IntoClosure<$crate::Html>) -> Self {
                self.entry.icon = Some(icon.into_closure());
                self
            }
            pub fn icon_position(mut self, position: $crate::infolist::IconPosition) -> Self {
                self.entry.icon_position = position;
                self
            }
            pub fn icon_after(self) -> Self {
                self.icon_position($crate::infolist::IconPosition::After)
            }
            /// 值的语义色，映射到主题的颜色变量。
            pub fn color(mut self, color: impl $crate::IntoClosure<$crate::Color>) -> Self {
                self.entry.color = Some(color.into_closure());
                self
            }
        }
    };
}

pub use crate::{entry_builders, entry_common_builders, entry_slot_builder, entry_slot_builders};
