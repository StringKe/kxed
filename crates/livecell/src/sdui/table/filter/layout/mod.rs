//! 筛选区排布与共享渲染上下文：折叠面板、栅格查询表单、顶部单行筛选栏、一行浮层标签、生效胶囊条与业务高级搜索弹窗。

mod bar;
mod chips;
mod light;
mod modal;
mod query;
mod query_drawer;

pub(crate) use bar::render as render_bar;
pub(crate) use chips::render as render_chips;
pub(crate) use light::render as render_light;
pub(crate) use modal::render as render_advanced_search;
pub(crate) use query::render as render_query;
pub(crate) use query_drawer::{
    scope_attrs as query_scope_attrs, trigger as render_query_trigger,
    write_scope_state as write_query_scope_state,
};

use super::{AdvancedSearch, PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, Variant};
use crate::sdui::table::state::{FILTER_SUBMIT, TableState};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, Style};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FiltersLayout {
    /// 工具条里的折叠面板加一条已生效指示带，控件一改就生效。
    Panel,
    /// 工具条上方的栅格查询表单：改动先成草稿，「查询」提交，「重置」恢复默认，超出的筛选项可折叠。
    Query,
    /// 工具条里一行紧凑的筛选标签，标签显示字段名与当前值，点开浮层编辑，「应用」提交。
    Light,
    /// 工具条里的单行筛选栏：基础筛选常显且改动即生效，次高频筛选收进抽屉、「应用」提交，可选业务高级搜索弹窗，已生效条件渲染为可逐条清除的胶囊；36rem 以下全部筛选收进底部抽屉。
    #[default]
    Bar,
}

/// 查询表单折叠时缺省显示的筛选项数。
pub const DEFAULT_VISIBLE_FILTERS: usize = 3;

/// 筛选区的全部界面文案。缺省按 page 的语言取 `sdui-*` 内置文案，产品可以整组替换。
pub struct FilterTexts {
    /// 面板标题，同时是查询表单与浮层筛选区的可访问名称。
    pub label: Closure<String>,
    pub clear_all: Closure<String>,
    /// 浮层筛选与胶囊单项清除按钮的文字，读屏名称是「文字 + 字段名」。
    pub clear: Closure<String>,
    pub submit: Closure<String>,
    pub reset: Closure<String>,
    pub apply: Closure<String>,
    pub expand: Closure<String>,
    pub collapse: Closure<String>,
    /// 窄屏与高级搜索弹窗的关闭按钮名称。
    pub close: Closure<String>,
    pub advanced: Closure<String>,
}

impl Default for FilterTexts {
    fn default() -> Self {
        let text = crate::sdui::i18n::msg;
        Self {
            label: text("sdui-filters"),
            clear_all: text("sdui-filters-clear"),
            clear: text("sdui-clear"),
            submit: text("sdui-filters-query"),
            reset: text("sdui-filters-reset"),
            apply: text("sdui-filters-apply"),
            expand: text("sdui-expand"),
            collapse: text("sdui-collapse"),
            close: text("sdui-close"),
            advanced: text("sdui-filters-advanced"),
        }
    }
}

/// 查询表单与浮层筛选的主题槽位。
impl ElementKind {
    pub const QUERY_FILTER: Self = Self::new("kxed-query-filter");
    pub const QUERY_FILTER_ACTIONS: Self = Self::new("kxed-query-filter-actions");
    pub const LIGHT_FILTER: Self = Self::new("kxed-light-filter");
    pub const LIGHT_FILTER_ITEM: Self = Self::new("kxed-light-filter-item");
    pub const LIGHT_FILTER_TRIGGER: Self = Self::new("kxed-light-filter-trigger");
    pub const LIGHT_FILTER_PANEL: Self = Self::new("kxed-light-filter-panel");
}

/// 只在渲染查询表单时挂上，其余页面不加载。
pub fn filter_layout_style() -> Style {
    crate::sdui::style!(file: "assets/filter-layout.css")
}

/// 一行浮层筛选标签样式；仅在 `LightFilter` / `FiltersLayout::Light` 渲染时按需加载。
pub fn filter_light_style() -> Style {
    crate::sdui::style!(file: "assets/filter-light.css")
}

/// 顶部单行筛选栏、高级抽屉、条件构建器、胶囊条与数值区间筛选的样式；仅在对应能力渲染时按需加载。
pub fn filter_advanced_style() -> Style {
    crate::sdui::style!(file: "assets/filter-advanced.css")
}

/// 查询卡片首格承接 `Table::searchable()` 时传递的标题与占位文。
pub(crate) struct QuerySearchMeta {
    pub label: String,
    pub placeholder: String,
}

/// 一次筛选区渲染的只读上下文，表格与独立筛选组件各自组装一份。
pub(crate) struct FilterArea<'a> {
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub filters: &'a [Box<dyn TableFilter>],
    pub advanced_search: Option<&'a AdvancedSearch>,
    pub texts: &'a FilterTexts,
    pub visible: usize,
    pub columns: Option<u8>,
    pub active_chips: bool,
    pub search: Option<QuerySearchMeta>,
    /// 窄屏的「筛选」入口是否随查询表单一起渲染。表格把它放进工具条，与搜索框同排；独立筛选区没有工具条。
    pub trigger: bool,
    /// 表格可刷新且排布为查询表单时，刷新键并入表单的操作行而不是单占工具条一行；值是按钮文案。
    pub refresh: Option<String>,
}

impl<'a> FilterArea<'a> {
    pub(crate) fn prepared(&self, filter: &dyn TableFilter) -> PreparedFilter<'a> {
        PreparedFilter::new(self.state, self.ctx, filter.keys())
    }

    pub(super) fn text(&self, text: &Closure<String>) -> String {
        text.get(&self.ctx)
    }

    /// DOM id 的前缀。表名已经是 URL 与 field path 安全的标识符，可以直接拼进 id。
    pub(super) fn id(&self, part: &str) -> String {
        format!("kxed-{part}-{}", self.state.table())
    }

    pub(super) fn has_explicit_advanced(&self) -> bool {
        self.filters.iter().any(|filter| filter.is_advanced())
    }

    pub(super) fn show_advanced_modal(&self) -> bool {
        self.advanced_search
            .is_some_and(|search| !search.is_empty())
    }

    /// 用户改过、与默认值不同且有取值的筛选。
    pub(super) fn is_active(&self, filter: &dyn TableFilter) -> bool {
        let prepared = self.prepared(filter);
        prepared.is_changed() && filter.summary(&prepared).is_some()
    }

    pub(super) fn advanced_active_count(&self) -> usize {
        self.advanced_search.map_or(0, |search| {
            search
                .all_filters()
                .into_iter()
                .filter(|filter| self.is_active(*filter))
                .count()
        })
    }

    pub(super) fn active_count(&self) -> usize {
        let search_active = usize::from(self.search.is_some() && self.state.has_active_search());
        let mut seen = std::collections::BTreeSet::new();
        let mut count = search_active;
        for filter in self.filters.iter().map(|f| &**f).chain(
            self.advanced_search
                .into_iter()
                .flat_map(AdvancedSearch::all_filters),
        ) {
            if seen.insert(filter.keys()) && self.is_active(filter) {
                count += 1;
            }
        }
        count
    }
}

/// 一个筛选项：可见标题加控件，与折叠面板同一种结构。
pub(crate) fn write_field(
    label: &str,
    hidden: bool,
    write_control: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class(ElementKind::FIELD.default_classes());
    if hidden {
        attrs = attrs.bool_attr("hidden", true);
    }
    render_field(attrs, label, write_control, sink);
}

/// 顶部筛选栏主行的一格：标签只给读屏器，筛选器自带的占位挪到悬停提示。
/// `pinned` 的格子进不了抽屉，窄屏也留在栏里。
pub(crate) fn write_hinted_field(
    label: &str,
    hint: Option<&str>,
    pinned: bool,
    write_control: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class(ElementKind::FIELD.default_classes());
    if pinned {
        attrs = attrs.class("kxed-bar-filter-pinned");
    }
    if let Some(hint) = hint.filter(|hint| !hint.is_empty()) {
        attrs = attrs.attr("title", hint);
    }
    render_field(attrs, label, write_control, sink);
}

fn render_field(
    attrs: AttrBag,
    label: &str,
    write_control: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let label_class = ElementKind::LABEL.default_classes();
    let control = crate::Lazy::new(write_control);
    sink.render(crate::view! {
        <div ..&attrs>
            <span class={label_class}>{label}</span>
            {&control}
        </div>
    });
}

/// 抽屉与高级面板里的一组草稿控件。
pub(super) fn write_draft_fields(
    area: &FilterArea<'_>,
    filters: &[&dyn TableFilter],
    sink: &mut RenderSink<'_>,
) {
    for filter in filters {
        let prepared = area.prepared(*filter).drafting();
        let label = filter.label(&area.ctx);
        write_field(
            &label,
            false,
            |inner| filter.control(&prepared, inner),
            sink,
        );
    }
}

/// 基础筛选里要在窄屏另放草稿控件的部分。高级搜索已声明同键的不再放：两份控件绑同一个草稿键，id 也重复。
pub(super) fn sheet_only<'f>(
    area: &FilterArea<'_>,
    basic: &[&'f dyn TableFilter],
) -> Vec<&'f dyn TableFilter> {
    let covered: std::collections::BTreeSet<String> = area
        .advanced_search
        .into_iter()
        .flat_map(AdvancedSearch::all_filters)
        .flat_map(|filter| filter.keys())
        .collect();
    basic
        .iter()
        .copied()
        .filter(|filter| !filter.keys().iter().all(|key| covered.contains(key)))
        .collect()
}

/// 基础筛选在抽屉里的那一份草稿控件，只在 36rem 以下露出；宽屏用栏里的即时控件。
pub(super) fn write_sheet_basic(
    area: &FilterArea<'_>,
    basic: &[&dyn TableFilter],
    sink: &mut RenderSink<'_>,
) {
    let basic = sheet_only(area, basic);
    if basic.is_empty() {
        return;
    }
    let fields = crate::Lazy::new(|s: &mut RenderSink<'_>| write_draft_fields(area, &basic, s));
    sink.render(crate::view! {
        <div class="kxed-bar-filter-drawer-basic">{&fields}</div>
    });
}

/// 文字与条数按宽窄屏各写一份，filter-advanced.css 按 36rem 二选一。
pub(super) const WIDE_ONLY: &str = "kxed-bar-filter-wide";
pub(super) const NARROW_ONLY: &str = "kxed-bar-filter-narrow";

pub(super) fn write_sized_label(size: &str, label: &str, count: usize, sink: &mut RenderSink<'_>) {
    let count_class = format!("kxed-query-filter-count {size}");
    sink.render(crate::view! {
        <span class={size}>{label}</span>
        @if count > 0 {
            <span class={&count_class}>{count}</span>
        }
    });
}

/// 抽屉标题按宽窄屏各写一份；面板用 `aria-labelledby` 指向它，隐藏的那份不进可访问名。
pub(super) fn write_sized_title(
    class: &str,
    id: &str,
    wide: &str,
    narrow: &str,
    sink: &mut RenderSink<'_>,
) {
    sink.render(crate::view! {
        <span class={class} id={id}>
            <span class={WIDE_ONLY}>{wide}</span>
            <span class={NARROW_ONLY}>{narrow}</span>
        </span>
    });
}

/// 发一次提交或重置动作的按钮。动作走 delegated click，浏览器在发出之前先把还在静默期的草稿送出。
/// 提交是主色 filled，重置是中性 default 变体。
pub(super) fn write_action_button(
    area: &FilterArea<'_>,
    label: &str,
    param: &str,
    primary: bool,
    sink: &mut RenderSink<'_>,
) {
    let variant = if primary {
        Variant::Filled
    } else {
        Variant::Default
    };
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(variant.class())
        .attr("type", "button")
        .data("livecell-click", area.state.filters_action())
        .data("livecell-params", serde_json::json!([param]).to_string());
    if param == FILTER_SUBMIT {
        attrs = attrs.data("kxed-filter-submit", "");
    }
    sink.render(crate::view! {
        <button ..&attrs>{label}</button>
    });
}

pub(super) fn write_submit_button(area: &FilterArea<'_>, label: &str, sink: &mut RenderSink<'_>) {
    write_action_button(area, label, FILTER_SUBMIT, true, sink);
}
