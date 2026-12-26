//! 布局组件的链式 builder 宏。跨列与栅格列数在多个布局之间形状一致，由宏统一生成；第三方布局组件用同样的宏就能拿到与内置布局完全一致的 API。

/// 生成四档 `column_span` builder，要求类型有一个名为 `$span` 的 `ColumnSpan` 成员。缺省的档由 CSS 沿断点链向上一档取值，只声明需要变化的那一档即可。
#[macro_export]
macro_rules! layout_span_builders {
    ($span:ident) => {
        pub fn column_span(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.$span.full = None;
            self.$span.base = Some(span.into_closure());
            self
        }
        pub fn column_span_sm(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.$span.full = None;
            self.$span.small = Some(span.into_closure());
            self
        }
        pub fn column_span_md(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.$span.full = None;
            self.$span.medium = Some(span.into_closure());
            self
        }
        pub fn column_span_lg(mut self, span: impl $crate::sdui::IntoClosure<u16>) -> Self {
            self.$span.full = None;
            self.$span.large = Some(span.into_closure());
            self
        }
        /// 占满父级栅格整行（`grid-column: 1 / -1`），在任意列数与断点下均不产生隐式轨道。
        pub fn column_span_full(self) -> Self {
            self.column_span_full_if(true)
        }
        pub fn column_span_full_if(mut self, full: impl $crate::sdui::IntoClosure<bool>) -> Self {
            self.$span.full = Some(full.into_closure());
            self
        }
    };
}

/// 生成四档 `columns` builder，要求类型有一个名为 `$columns` 的 `GridColumns` 成员。
#[macro_export]
macro_rules! layout_columns_builders {
    ($columns:ident) => {
        pub fn columns(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.$columns.base = Some(columns.into_closure());
            self
        }
        pub fn columns_sm(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.$columns.small = Some(columns.into_closure());
            self
        }
        pub fn columns_md(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.$columns.medium = Some(columns.into_closure());
            self
        }
        pub fn columns_lg(mut self, columns: impl $crate::sdui::IntoClosure<u8>) -> Self {
            self.$columns.large = Some(columns.into_closure());
            self
        }
    };
}

// `#[macro_export]` 把宏放到 crate root 而不是本 module，这一行把它引回来，`kxed_livecell_sdui::layouts::layout_span_builders` 因此与其他 builder 宏同一形状。
pub use crate::sdui::{layout_columns_builders, layout_span_builders};

macro_rules! layout_children_builders {
    () => {
        pub fn child(mut self, child: impl $crate::sdui::schema::SchemaComponent) -> Self {
            self.children
                .push($crate::sdui::schema::SchemaNode::component(child));
            self
        }

        pub fn schema(mut self, schema: impl $crate::sdui::schema::IntoSchema) -> Self {
            self.schema = schema.into_schema();
            self
        }

        pub fn children(
            mut self,
            children: impl IntoIterator<Item = $crate::sdui::schema::SchemaNode>,
        ) -> Self {
            self.children.extend(children);
            self
        }
    };
}
pub(super) use layout_children_builders;

macro_rules! layout_visibility_builders {
    () => {
        pub fn visible(mut self, visible: impl $crate::sdui::schema::IntoClosure<bool>) -> Self {
            self.visible = visible.into_closure();
            self
        }

        pub fn hidden(self) -> Self {
            self.hidden_if(true)
        }

        pub fn hidden_if(mut self, hidden: impl $crate::sdui::schema::IntoClosure<bool>) -> Self {
            let hidden = hidden.into_closure();
            self.visible = $crate::sdui::schema::Closure::new(move |ctx| !hidden.get(ctx));
            self
        }
    };
}
pub(super) use layout_visibility_builders;

/// 生成容器级业务条件可见 builder：条件为假时在浏览器端 `x-show` 隐藏，并在服务端自动向子字段传播（隐藏即不校验不提交，除非子字段显式 `.saved(true)`）。
macro_rules! layout_condition_builders {
    () => {
        pub fn visible_when(mut self, condition: $crate::sdui::schema::Condition) -> Self {
            self.visible_when = Some(condition);
            self
        }

        pub fn hidden_when(self, condition: $crate::sdui::schema::Condition) -> Self {
            self.visible_when(condition.not())
        }
    };
}
pub(super) use layout_condition_builders;
