//! 排版与内容槽位 builder：尺寸、焦点、提示、栅格跨列、复制按钮与 label/控件周围的八个槽。

/// 生成 `size`、`autofocus`、`hidden`、`tooltip`、`column_span` 与 `copyable` builder。
#[macro_export]
macro_rules! field_layout_builders {
    () => {
        /// 同一行的字段、按钮取同一档，高度才能对齐。
        pub fn size(mut self, size: impl $crate::IntoClosure<$crate::Size>) -> Self {
            self.field.size = size.into_closure();
            self
        }
        pub fn autofocus(self) -> Self {
            self.autofocus_if(true)
        }
        pub fn autofocus_if(mut self, autofocus: impl $crate::IntoClosure<bool>) -> Self {
            self.field.autofocus = autofocus.into_closure();
            self
        }
        /// `visible` 的反向糖，条件成立时字段整体不渲染。
        pub fn hidden(self) -> Self {
            self.hidden_if(true)
        }
        pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {
            let hidden = hidden.into_closure();
            self.field.visible = $crate::Closure::new(move |ctx| !hidden.get(ctx));
            self
        }
        /// 写成 title 属性加一段屏幕阅读器可见文本，不引入 JS。
        pub fn tooltip(mut self, tooltip: impl $crate::IntoClosure<String>) -> Self {
            self.field.tooltip = Some(tooltip.into_closure());
            self
        }
        pub fn column_span(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
            self.field.column_span.base = Some(span.into_closure());
            self
        }
        pub fn column_span_sm(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
            self.field.column_span.small = Some(span.into_closure());
            self
        }
        pub fn column_span_md(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
            self.field.column_span.medium = Some(span.into_closure());
            self
        }
        pub fn column_span_lg(mut self, span: impl $crate::IntoClosure<u16>) -> Self {
            self.field.column_span.large = Some(span.into_closure());
            self
        }
        pub fn copyable(self) -> Self {
            self.copyable_if(true)
        }
        pub fn copyable_if(mut self, copyable: impl $crate::IntoClosure<bool>) -> Self {
            self.field.copyable = copyable.into_closure();
            self
        }
        pub fn copy_label(mut self, label: impl $crate::IntoClosure<String>) -> Self {
            self.field.copy_label = label.into_closure();
            self
        }
    };
}

/// 生成 label 与控件周围八个内容槽的 builder，槽内是任意 `Html`。
#[macro_export]
macro_rules! field_slot_builders {
    () => {
        $crate::schema::field_api::field_slot_builder!(above_label);
        $crate::schema::field_api::field_slot_builder!(before_label);
        $crate::schema::field_api::field_slot_builder!(after_label);
        $crate::schema::field_api::field_slot_builder!(below_label);
        $crate::schema::field_api::field_slot_builder!(above_content);
        $crate::schema::field_api::field_slot_builder!(before_content);
        $crate::schema::field_api::field_slot_builder!(after_content);
        $crate::schema::field_api::field_slot_builder!(below_content);
    };
}

/// 单个内容槽的 builder，`field_slot_builders!` 用它批量展开。
#[macro_export]
macro_rules! field_slot_builder {
    ($slot:ident) => {
        pub fn $slot(mut self, content: impl $crate::IntoClosure<$crate::Html>) -> Self {
            self.field.slots.$slot = Some(content.into_closure());
            self
        }
    };
}
