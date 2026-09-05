//! 自定义筛选器：收一个 Schema，任意字段组合都能当筛选器用。字段名用
//! `TableState::filter_path` 取，一条更新因此既写进 store 又落到查询的同一维筛选上。

use super::{PreparedFilter, TableFilter};
use crate::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource};
use crate::Html;

pub struct CustomFilter {
    keys: Vec<String>,
    label: Closure<String>,
    schema: SchemaSource,
    indicator: Option<Closure<String>>,
}

impl CustomFilter {
    /// `keys` 是这组字段占用的筛选键，指示条上的清除按钮按它们一次清干净。
    pub fn make(
        label: impl IntoClosure<String>,
        keys: impl IntoIterator<Item = impl Into<String>>,
        schema: impl IntoSchema,
    ) -> Self {
        Self {
            keys: keys.into_iter().map(Into::into).collect(),
            label: label.into_closure(),
            schema: schema.into_schema(),
            indicator: None,
        }
    }

    /// 自定义指示文字。不设置时按各维当前值拼出来。
    pub fn indicator(mut self, indicator: impl IntoClosure<String>) -> Self {
        self.indicator = Some(indicator.into_closure());
        self
    }
}

impl TableFilter for CustomFilter {
    fn keys(&self) -> Vec<String> {
        self.keys.clone()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    fn control(&self, filter: &PreparedFilter<'_>) -> Html {
        let ctx = filter.ctx();
        self.schema.get(ctx).render(ctx)
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        if !filter.is_active() {
            return None;
        }
        if let Some(indicator) = &self.indicator {
            let text = indicator.get(filter.ctx());
            return (!text.is_empty()).then_some(text);
        }
        let values: Vec<String> = self
            .keys
            .iter()
            .map(|key| filter.text(key))
            .filter(|text| !text.is_empty())
            .collect();
        Some(format!(
            "{}: {}",
            self.label.get(filter.ctx()),
            values.join(", ")
        ))
    }
}
