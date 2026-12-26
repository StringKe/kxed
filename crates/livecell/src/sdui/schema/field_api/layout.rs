//! 排版与内容槽位 builder：尺寸、焦点、提示、栅格跨列、复制按钮与 label/控件周围的八个槽。

/// 生成 `size`、`autofocus`、`tooltip`、`column_span` 与 `copyable` builder。
#[macro_export]
macro_rules! field_layout_builders {
    () => {
        /// 同一行的字段、按钮取同一档，高度才能对齐。
        pub fn size(mut self, size: impl $crate::sdui::IntoClosure<$crate::sdui::Size>) -> Self {
            self.field.size = size.into_closure();
            self
        }
        pub fn autofocus(self) -> Self {
            self.autofocus_if(true)
        }
        pub fn autofocus_if(mut self, autofocus: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.autofocus = autofocus.into_closure();
            self
        }
        /// 写成 title 属性加一段屏幕阅读器可见文本，不引入 JS。
        pub fn tooltip(mut self, tooltip: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.field.tooltip = Some(tooltip.into_closure());
            self
        }
        pub fn column_span(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.field.column_span.full = None;
            self.field.column_span.base = Some(span.into_closure());
            self
        }
        pub fn column_span_sm(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.field.column_span.full = None;
            self.field.column_span.small = Some(span.into_closure());
            self
        }
        pub fn column_span_md(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.field.column_span.full = None;
            self.field.column_span.medium = Some(span.into_closure());
            self
        }
        pub fn column_span_lg(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.field.column_span.full = None;
            self.field.column_span.large = Some(span.into_closure());
            self
        }
        /// 占满父级栅格整行（`grid-column: 1 / -1`），在任意列数与断点下均不产生隐式轨道。
        pub fn column_span_full(self) -> Self {
            self.column_span_full_if(true)
        }
        pub fn column_span_full_if(mut self, full: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.column_span.full = Some(full.into_closure());
            self
        }
        pub fn copyable(self) -> Self {
            self.copyable_if(true)
        }
        pub fn copyable_if(mut self, copyable: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.field.copyable = copyable.into_closure();
            self
        }
        pub fn copy_label(mut self, label: impl $crate::sdui::IntoClosure<String>) -> Self {
            self.field.copy_label = label.into_closure();
            self
        }
    };
}

/// 生成 label 与控件周围八个内容槽的 builder，统一接收文本、组件、Action、元组、数组与闭包。
#[macro_export]
macro_rules! field_slot_builders {
    () => {
        $crate::sdui::schema::field_api::field_slot_builder!(above_label);
        $crate::sdui::schema::field_api::field_slot_builder!(before_label);
        $crate::sdui::schema::field_api::field_slot_builder!(after_label);
        $crate::sdui::schema::field_api::field_slot_builder!(below_label);
        $crate::sdui::schema::field_api::field_slot_builder!(above_content);
        $crate::sdui::schema::field_api::field_slot_builder!(before_content);
        $crate::sdui::schema::field_api::field_slot_builder!(after_content);
        $crate::sdui::schema::field_api::field_slot_builder!(below_content);
    };
}

/// 单个内容槽的 builder，`field_slot_builders!` 用它批量展开。
#[macro_export]
macro_rules! field_slot_builder {
    ($slot:ident) => {
        pub fn $slot<M>(mut self, content: impl $crate::sdui::IntoSchemaSlot<M>) -> Self {
            self.field.slots.$slot = Some(content.into_schema_slot());
            self
        }
    };
}
