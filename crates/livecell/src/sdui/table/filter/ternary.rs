//! 三态筛选器：真 / 假 / 全部。控件回传 `true` 与 `false` 两个字符串，`TableState::defaults` 里给这一维一个布尔默认值就会回解成真正的 JSON 布尔；没给时查询里是字符串，内置数据源照样按布尔列比对，自己取数用 `TableQuery::filter_bool`。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::RenderSink;
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::FilterKey;
use serde_json::Value;

pub struct TernaryFilter {
    key: String,
    label: Option<Closure<String>>,
    truthy: Closure<String>,
    falsy: Closure<String>,
    all: Closure<String>,
    tier: FilterTier,
}

impl TernaryFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            truthy: crate::sdui::i18n::msg("sdui-yes"),
            falsy: crate::sdui::i18n::msg("sdui-no"),
            all: crate::sdui::i18n::msg("sdui-all"),
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享类型化筛选键构造三态筛选器，前后端共用同一个键名。
    pub fn for_key(key: FilterKey) -> Self {
        Self::make(key.name())
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn labels(
        mut self,
        truthy: impl IntoClosure<String>,
        falsy: impl IntoClosure<String>,
    ) -> Self {
        self.truthy = truthy.into_closure();
        self.falsy = falsy.into_closure();
        self
    }

    /// 「全部」那一项的文字，选中它等于清掉这一维。
    pub fn all_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.all = label.into_closure();
        self
    }

    /// 把筛选值读成三态。布尔与 `true`/`1`/`on`/`yes` 这类字符串都认，`RecordSource` 因此不必关心这一维是从 URL 还是从控件来的。
    pub fn state(value: Option<&Value>) -> Option<bool> {
        crate::sdui::value::boolean_state(value)
    }
}

impl TableFilter for TernaryFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.key.clone()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => crate::sdui::schema::field::humanize(&self.key),
        }
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let ctx = filter.ctx();
        let selected = match Self::state(filter.value(&self.key)) {
            Some(true) => "true",
            Some(false) => "false",
            None => "",
        };
        SimpleSelect::new(self.label(ctx), selected)
            .model(filter.target(&self.key))
            .options([
                SimpleOption::new(
                    "",
                    filter
                        .placeholder(self.label(ctx), Some(self.all.get(ctx)))
                        .unwrap_or_default(),
                ),
                SimpleOption::new("true", self.truthy.get(ctx)),
                SimpleOption::new("false", self.falsy.get(ctx)),
            ])
            .render(sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let state = Self::state(filter.value(&self.key))?;
        Some(if state {
            self.truthy.get(filter.ctx())
        } else {
            self.falsy.get(filter.ctx())
        })
    }
}
