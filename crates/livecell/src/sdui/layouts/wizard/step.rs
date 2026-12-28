//! 向导的一步：自己的 schema、可选的图标与描述，以及进入下一步之前要满足的规则。规则复用字段旁边声明的同一份 `Rule`，HTML 约束与服务端判定因此不会各自漂移。

use super::StepStatus;
use crate::sdui::layouts::builders::{layout_condition_builders, layout_visibility_builders};
use crate::sdui::layouts::span::GridColumns;
use crate::sdui::schema::{
    Closure, ClosureCtx, Condition, IntoClosure, IntoSchema, Schema, SchemaSource,
};
use crate::sdui::{AsField, PreEscaped, Validator};

pub struct Step {
    pub(super) label: Closure<String>,
    pub(super) description: Option<Closure<String>>,
    pub(super) icon: Option<Closure<PreEscaped<String>>>,
    pub(super) schema: SchemaSource,
    pub(super) validator: Validator,
    pub(super) skippable: Closure<bool>,
    pub(super) status: Option<Closure<StepStatus>>,
    pub(super) visible: Closure<bool>,
    pub(super) visible_when: Option<Condition>,
    pub(super) columns: GridColumns,
}

impl Step {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            description: None,
            icon: None,
            schema: Schema::new().into_schema(),
            validator: Validator::new(),
            skippable: Closure::value(false),
            status: None,
            visible: Closure::value(true),
            visible_when: None,
            columns: GridColumns::default(),
        }
    }

    crate::sdui::layouts::layout_columns_builders!(columns);
    layout_visibility_builders!();
    layout_condition_builders!();

    /// 覆盖从步进进度推出的状态，例如服务端判定这一步的异步处理失败。
    pub fn status(mut self, status: impl IntoClosure<StepStatus>) -> Self {
        self.status = Some(status.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 步骤标题下的一行说明。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 步骤标题前的图标，内容是任意 `PreEscaped<String>`（或内置 `Icon`）。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 把一个字段纳入本步的校验。字段类型可以各不相同，`AsField` 负责取出通用层。
    pub fn field(mut self, field: &impl AsField) -> Self {
        self.validator = std::mem::take(&mut self.validator).field(field);
        self
    }

    pub fn fields<'a, F>(mut self, fields: impl IntoIterator<Item = &'a F>) -> Self
    where
        F: AsField + 'a,
    {
        self.validator = std::mem::take(&mut self.validator).fields(fields);
        self
    }

    /// 直接换掉本步的校验器，供已经在别处组装好 `Validator` 的产品复用。
    pub fn validate(mut self, validator: Validator) -> Self {
        self.validator = validator;
        self
    }

    /// 本步不阻挡前进，规则仍然可以在提交时统一跑。
    pub fn skippable(self) -> Self {
        self.skippable_if(true)
    }

    pub fn skippable_if(mut self, skippable: impl IntoClosure<bool>) -> Self {
        self.skippable = skippable.into_closure();
        self
    }

    /// 本步此刻阻挡前进的全部文案。可跳过时恒为空。
    pub(super) fn messages(&self, ctx: &ClosureCtx<'_>, skip_all: bool) -> Vec<String> {
        if skip_all || self.skippable.get(ctx) {
            return Vec::new();
        }
        self.validator.run_in(ctx).into_values().flatten().collect()
    }
}
