//! 筛选器体系：每个筛选器是一个控件、一条「已生效」指示与一段值摘要，按面板、查询表单、顶部筛选栏或浮层标签排布。
//! 筛选值仍然进 URL 的 `<表>_f_<键>` 命名空间，`TableQuery` 只负责携带，判定与取数由 `RecordSource` 实现。

mod advanced_panel;
mod advanced_search;
mod bar;
mod batch_text;
mod composite;
mod custom;
mod date;
mod date_preset;
mod date_range;
mod layout;
mod number_range;
mod select;
mod standalone;
mod ternary;
mod text;

pub use advanced_panel::AdvancedSearchPanel;
pub use advanced_search::{
    AdvancedSearch, AdvancedSearchPresentation, FilterSection, SearchTab, SearchTabs,
};
pub use bar::FilterBar;
pub(crate) use bar::wrap_tier;
pub use batch_text::BatchTextFilter;
pub use composite::CompositeFilter;
pub use custom::CustomFilter;
pub use date::DateFilter;
pub(crate) use date_preset::parse_ymd;
pub use date_preset::{DateRangeBounds, DateRangePreset, next_day_ymd, today_in_offset};
pub use date_range::DateRangeFilter;
pub use layout::{
    DEFAULT_VISIBLE_FILTERS, FilterTexts, FiltersLayout, filter_advanced_style, filter_layout_style,
};
pub(crate) use layout::{
    FilterArea, QuerySearchMeta, query_scope_attrs, render_bar, render_chips, render_light,
    render_query, render_query_trigger, write_query_scope_state,
};
pub use number_range::NumberRangeFilter;
#[cfg(feature = "fly")]
pub(crate) use select::{AsyncFilterOptionsLoader, FilterOptionsSource};
pub use select::{FilterOption, SelectFilter};
pub use standalone::{BarFilter, FilterState, LightFilter, QueryFilter};
pub use ternary::TernaryFilter;
pub use text::{TextFilter, TextFilterMatch};

use super::state::TableState;
use crate::sdui::RenderSink;
use crate::sdui::schema::ClosureCtx;
use serde_json::Value;

/// 筛选器所属层级：基础项默认常显在顶栏或主行，高级项收进高级抽屉或折叠区。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilterTier {
    #[default]
    Basic,
    Advanced,
}

/// 一个筛选器的合同。第三方实现它就能与内置筛选器混排在同一个面板里。
pub trait TableFilter: Send + Sync + 'static {
    /// 本筛选器占用的筛选键。多数筛选器只占一个键，日期区间与数值区间各占两个。
    fn keys(&self) -> Vec<String>;

    /// 不直接编码进 GET URL、改由服务端短句柄 `<表>_fref` 跨翻页与导出传递的筛选键（如大批量账号/ID 文本框）。
    fn off_url_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// 取值是数组的筛选键（多选）。地址上只有逗号分隔的文字，靠它读回数组。
    fn multi_keys(&self) -> Vec<String> {
        Vec::new()
    }

    /// 面板里这一格的标题。
    fn label(&self, ctx: &ClosureCtx<'_>) -> String;

    /// 按筛选键（或区间基名）返回对应控件的显示名；复合筛选器可递归匹配其子项。
    fn label_for_key(&self, key: &str, ctx: &ClosureCtx<'_>) -> Option<String> {
        let matched = self.keys().iter().any(|k| {
            k == key
                || k.strip_suffix("_from") == Some(key)
                || k.strip_suffix("_to") == Some(key)
                || k.strip_suffix("_min") == Some(key)
                || k.strip_suffix("_max") == Some(key)
        });
        matched.then(|| self.label(ctx))
    }

    /// 筛选器分层；缺省归为基础层。
    fn tier(&self) -> FilterTier {
        FilterTier::Basic
    }

    fn is_advanced(&self) -> bool {
        self.tier() == FilterTier::Advanced
    }

    /// 控件认不认 `PreparedFilter::drafting`。返回 false 的筛选器在窄屏留在顶部筛选栏里，不进抽屉。
    fn has_draft(&self) -> bool {
        true
    }

    /// 面板里的控件。控件绑到 `PreparedFilter::target`，一条更新既写进 store 又落到查询。
    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>);

    /// 已生效筛选的指示文字。返回 None 表示这一维当前没有生效，指示条上不出现。
    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String>;

    /// 浮层筛选标签上的值摘要，不含标题。缺省从 `indicator` 去掉 `<标题>: ` 前缀得到。
    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let text = self.indicator(filter)?;
        let prefix = format!("{}: ", self.label(filter.ctx()));
        Some(match text.strip_prefix(prefix.as_str()) {
            Some(rest) => rest.to_string(),
            None => text,
        })
    }

    /// 没有生效值时浮层筛选标签上显示的默认范围，例如去掉空项的下拉不选时代表的档位；缺省没有。
    fn idle_summary(&self, _ctx: &ClosureCtx<'_>) -> Option<String> {
        None
    }

    /// 筛选器自带的占位文字（如「例如：1008805」）。顶部筛选栏主行用标题顶替占位时，把它写进悬停提示。
    fn placeholder_hint(&self, _ctx: &ClosureCtx<'_>) -> Option<String> {
        None
    }

    /// 是否隐藏单元格外层静态标签（如复合前置条件格自带维度下拉，不重复占标签宽度）。
    fn is_outer_label_hidden(&self) -> bool {
        false
    }

    /// 复合前置条件格注册组 `(group_id, option_keys)`，供能力白名单校验并在切维度时清理兄弟草稿。
    fn composite_group(&self) -> Option<(String, Vec<Vec<String>>)> {
        None
    }

    /// 展开到 Chips 条上的 `(标签, 值摘要, 清除地址)` 条目；复合条件格可按激活子筛选项拆条。
    fn active_chips(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String, String)> {
        self.summary(filter)
            .filter(|_| filter.is_changed())
            .map(|value| vec![(self.label(filter.ctx()), value, filter.clear_url())])
            .unwrap_or_default()
    }

    /// 声明了 `options_async` 的筛选器返回 `(key, loader)`，由 `ListPage` 在 `mount` 阶段并发拉取并缓存。
    #[cfg(feature = "fly")]
    fn async_options_loader(&self) -> Option<(String, select::AsyncFilterOptionsLoader)> {
        None
    }

    /// 复合筛选器可同时返回多个子筛选器的 `options_async` 加载器。
    #[cfg(feature = "fly")]
    fn async_options_loaders(&self) -> Vec<(String, select::AsyncFilterOptionsLoader)> {
        self.async_options_loader().into_iter().collect()
    }
}

/// 一次筛选器渲染的已解析态：当前值、控件 target 与清除链接都已经按表名限定。
pub struct PreparedFilter<'a> {
    state: &'a TableState,
    ctx: ClosureCtx<'a>,
    keys: Vec<String>,
    drafting: bool,
    label_placeholder: bool,
}

impl<'a> PreparedFilter<'a> {
    pub fn new(state: &'a TableState, ctx: ClosureCtx<'a>, keys: Vec<String>) -> Self {
        Self {
            state,
            ctx,
            keys,
            drafting: false,
            label_placeholder: false,
        }
    }

    /// 顶部筛选栏主行的字段标签只给读屏器，控件改用标题当占位；筛选器自带的占位由栏挪到悬停提示。
    pub fn label_as_placeholder(mut self) -> Self {
        self.label_placeholder = true;
        self
    }

    /// 控件该显示的占位：标题顶替占位时取 `label`，否则取筛选器自带的 `own`。
    pub fn placeholder(&self, label: String, own: Option<String>) -> Option<String> {
        if self.label_placeholder {
            Some(label)
        } else {
            own
        }
    }

    /// 草稿模式：控件绑到 `draft_<键>`，显示草稿值，没动过的维度显示已生效的值。
    /// 查询表单、浮层筛选与高级面板用它，改动要等「查询」或「应用」才进入查询。
    pub fn drafting(mut self) -> Self {
        self.drafting = true;
        self
    }

    pub const fn is_drafting(&self) -> bool {
        self.drafting
    }

    pub const fn ctx(&self) -> &ClosureCtx<'a> {
        &self.ctx
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// 某一维筛选的当前值。取自查询而不是 store：查询是从 URL 重建的那一份，让 store 决定显示什么会在重挂后显示一个并未生效的筛选。
    pub fn value(&self, key: &str) -> Option<&'a Value> {
        let state: &'a TableState = self.state;
        if self.drafting
            && let Some(draft) = state.filter_draft(key)
        {
            return (!is_blank(draft)).then_some(draft);
        }
        state.query().filter(key)
    }

    /// 当前值的文本化结果。数组按逗号展开，缺席是空串。
    pub fn text(&self, key: &str) -> String {
        crate::sdui::value::cell_text(self.value(key))
    }

    /// 控件的 wire target，例如 `field:$table.users.f_status`；草稿模式下是 `field:$table.users.draft_status`。
    pub fn target(&self, key: &str) -> String {
        if self.drafting {
            self.state.draft_target(key)
        } else {
            self.state.filter_target(key)
        }
    }

    /// 自定义控件的字段名，与 `target` 指向同一条路径：草稿模式下是 `$table.users.draft_status`。
    pub fn field_name(&self, key: &str) -> String {
        if self.drafting {
            self.state.draft_path(key)
        } else {
            self.state.filter_path(key)
        }
    }

    pub(crate) fn filters_action(&self) -> String {
        self.state.filters_action()
    }

    /// 本筛选器是否有任何一维生效。
    pub fn is_active(&self) -> bool {
        self.keys.iter().any(|key| self.value(key).is_some())
    }

    /// 已生效的取值是否与默认值不同。标签、条数与清除入口只认这种筛选，默认值是页面声明的初始范围。
    pub fn is_changed(&self) -> bool {
        let (query, defaults) = (self.state.query(), self.state.defaults());
        self.keys
            .iter()
            .any(|key| query.filter(key) != defaults.filter(key))
    }

    /// 本筛选器全部维度回到默认值之后的地址。清除走链接而不是按钮：它是可分享、可回退的状态。
    pub fn clear_url(&self) -> String {
        self.state.clear_filters_url(&self.keys)
    }

    /// 一次性写入多维筛选值之后的地址，供日期预设等组合筛选控件使用。
    pub fn set_filters_url(&self, pairs: &[(&str, &str)]) -> String {
        self.state.set_filters_url(pairs)
    }

    pub(crate) fn composite_dim(&self, id: &str) -> Option<usize> {
        self.state.composite_dim(id)
    }

    pub(crate) fn composite_dim_target(&self, id: &str) -> String {
        self.state.composite_dim_target(id)
    }

    pub(crate) fn sub_prepared(&self, keys: Vec<String>) -> Self {
        Self {
            state: self.state,
            ctx: self.ctx,
            keys,
            drafting: self.drafting,
            label_placeholder: self.label_placeholder,
        }
    }
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// 多选值里是否包含某个选项。单值按一个元素处理。
pub(crate) fn contains_option(value: Option<&Value>, option: &str) -> bool {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .any(|item| crate::sdui::value::cell_text(Some(item)) == option),
        Some(other) => crate::sdui::value::cell_text(Some(other)) == option,
        None => false,
    }
}
