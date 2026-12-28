//! 折叠组里的一个面板：标题、左侧图标、额外操作区与正文。

use crate::sdui::PreEscaped;
use crate::sdui::icons::IntoIcon;
use crate::sdui::layouts::builders::{layout_condition_builders, layout_visibility_builders};
use crate::sdui::layouts::span::state_segment;
use crate::sdui::schema::{
    Closure, Condition, IntoClosure, IntoSchema, IntoSchemaSlot, Schema, SchemaSlot, SchemaSource,
};

pub struct CollapsePanel {
    pub(super) key: String,
    pub(super) header: Closure<String>,
    pub(super) icon: Option<PreEscaped<String>>,
    pub(super) schema: SchemaSource,
    pub(super) content: Option<SchemaSlot>,
    pub(super) extra: Option<SchemaSlot>,
    pub(super) disabled: Closure<bool>,
    pub(super) visible: Closure<bool>,
    pub(super) visible_when: Option<Condition>,
}

impl CollapsePanel {
    /// `key` 是面板在 store 与 DOM 里的身份，规整成只含字母、数字、`-` 与 `_` 的标识符。
    pub fn make(key: impl Into<String>, header: impl IntoClosure<String>) -> Self {
        Self {
            key: state_segment(&key.into(), "panel"),
            header: header.into_closure(),
            icon: None,
            schema: Schema::new().into_schema(),
            content: None,
            extra: None,
            disabled: Closure::value(false),
            visible: Closure::value(true),
            visible_when: None,
        }
    }

    /// 标题左侧的图标，接受内置图标或 [`PreEscaped`] 包装的自定义 SVG。
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn content<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.content = Some(content.into_schema_slot());
        self
    }

    /// 标题栏右侧的操作区。它在 `<summary>` 之外渲染，里面的按钮不会触发开合。
    pub fn extra<M>(mut self, extra: impl IntoSchemaSlot<M>) -> Self {
        self.extra = Some(extra.into_schema_slot());
        self
    }

    /// 禁用的面板不能开合，store 里的取值也被忽略，只按声明的默认开合渲染。
    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    layout_visibility_builders!();
    layout_condition_builders!();

    pub fn key(&self) -> &str {
        &self.key
    }
}
