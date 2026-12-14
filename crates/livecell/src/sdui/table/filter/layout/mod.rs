//! 筛选区排布与共享渲染上下文：折叠面板、栅格查询表单、顶部单行筛选栏、一行浮层标签、生效胶囊条与高级条件构建器。

mod bar;
mod builder;
mod builder_value;
mod chips;
mod light;
mod query;

pub(crate) use bar::render as render_bar;
pub(crate) use light::render as render_light;
pub(crate) use query::{
    render as render_query, scope_attrs as query_scope_attrs, trigger as render_query_trigger,
    write_scope_state as write_query_scope_state,
};

use super::{FilterBuilder, PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind};
use crate::sdui::table::state::{TableState, FILTER_MODE, FILTER_SUBMIT};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, Style};

/// 筛选区排布。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FiltersLayout {
    /// 工具条里的折叠面板加一条已生效指示带，控件一改就生效。
    #[default]
    Panel,
    /// 工具条上方的栅格查询表单：改动先成草稿，「查询」提交，「重置」恢复默认，超出的筛选项可折叠。
    Query,
    /// 工具条里一行紧凑的筛选标签，标签显示字段名与当前值，点开浮层编辑，「应用」提交。
    Light,
    /// 工具条上方的单行筛选栏：基础筛选常显，高级筛选与条件构建器收进抽屉，已生效条件渲染为可逐条清除的胶囊。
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
    /// 窄屏与高级筛选抽屉的关闭按钮名称。
    pub close: Closure<String>,
    pub advanced: Closure<String>,
    pub mode_simple: Closure<String>,
    pub mode_advanced: Closure<String>,
    pub match_all: Closure<String>,
    pub match_any: Closure<String>,
    pub add_condition: Closure<String>,
    pub remove_condition: Closure<String>,
    pub clear_conditions: Closure<String>,
    pub empty_conditions: Closure<String>,
    pub field: Closure<String>,
    pub operator: Closure<String>,
    pub value: Closure<String>,
    pub value_to: Closure<String>,
}

impl Default for FilterTexts {
    fn default() -> Self {
        let text = crate::sdui::i18n::msg;
        Self {
            label: text("sdui-filters"),
            clear_all: text("sdui-filters-clear"),
            clear: text("sdui-clear"),
            submit: text("sdui-search"),
            reset: text("sdui-filters-reset"),
            apply: text("sdui-filters-apply"),
            expand: text("sdui-expand"),
            collapse: text("sdui-collapse"),
            close: text("sdui-close"),
            advanced: text("sdui-filters-advanced"),
            mode_simple: text("sdui-filter-mode-simple"),
            mode_advanced: text("sdui-filter-mode-advanced"),
            match_all: text("sdui-filter-match-all"),
            match_any: text("sdui-filter-match-any"),
            add_condition: text("sdui-filter-add-condition"),
            remove_condition: text("sdui-filter-remove-condition"),
            clear_conditions: text("sdui-filter-clear-conditions"),
            empty_conditions: text("sdui-filter-empty-conditions"),
            field: text("sdui-filter-field"),
            operator: text("sdui-filter-operator"),
            value: text("sdui-filter-value"),
            value_to: text("sdui-filter-value-to"),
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

/// 只在渲染查询表单或浮层筛选时挂上，其余页面不加载。
pub fn filter_layout_style() -> Style {
    crate::sdui::style!(file: "assets/filter-layout.css")
}

/// 顶部单行筛选栏、高级抽屉、条件构建器、胶囊条与数值区间筛选的样式；仅在对应能力渲染时按需加载。
pub fn filter_advanced_style() -> Style {
    crate::sdui::style!(file: "assets/filter-advanced.css")
}

/// 一次筛选区渲染的只读上下文，表格与独立筛选组件各自组装一份。
pub(crate) struct FilterArea<'a> {
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub filters: &'a [Box<dyn TableFilter>],
    pub builder: Option<&'a FilterBuilder>,
    pub texts: &'a FilterTexts,
    pub visible: usize,
    pub columns: Option<u8>,
    pub active_chips: bool,
    /// 窄屏的「筛选」入口是否随查询表单一起渲染。表格把它放进工具条，与搜索框同排；独立筛选区没有工具条。
    pub trigger: bool,
}

impl<'a> FilterArea<'a> {
    pub(super) fn prepared(&self, filter: &dyn TableFilter) -> PreparedFilter<'a> {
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

    pub(super) fn active_count(&self) -> usize {
        let simple = self
            .filters
            .iter()
            .filter(|filter| filter.summary(&self.prepared(&***filter)).is_some())
            .count();
        simple + self.state.query().conditions().len()
    }
}

/// 一个筛选项：可见标题加控件，与折叠面板同一种结构。
pub(super) fn write_field(
    label: &str,
    hidden: bool,
    write_control: impl Fn(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class(ElementKind::FIELD.default_classes());
    if hidden {
        attrs = attrs.bool_attr("hidden", true);
    }
    let label_class = ElementKind::LABEL.default_classes();
    let control = crate::Lazy::new(write_control);
    sink.render(crate::view! {
        <div ..&attrs>
            <span class={label_class}>{label}</span>
            {&control}
        </div>
    });
}

/// 发一次提交或重置动作的按钮。动作走 delegated click，浏览器在发出之前先把还在静默期的草稿送出。
/// 主次对比只靠颜色：提交是主色 filled，重置是中性 default，两者同为 filled 外形。
pub(super) fn write_action_button(
    area: &FilterArea<'_>,
    label: &str,
    param: &str,
    primary: bool,
    sink: &mut RenderSink<'_>,
) {
    let color = if primary {
        Color::Primary
    } else {
        Color::Default
    };
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(color.class())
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

/// 普通模式 / 高级模式切换条。
pub(super) fn write_mode_switch(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) {
    let advanced = area.state.filter_mode().is_advanced();
    let simple_label = area.text(&area.texts.mode_simple);
    let adv_label = area.text(&area.texts.mode_advanced);
    let action = area.state.filters_action();
    let simple_attrs = mode_btn_attrs(&action, "simple", !advanced);
    let adv_attrs = mode_btn_attrs(&action, "advanced", advanced);
    let group_label = area.text(&area.texts.label);
    sink.render(crate::view! {
        <div class="kxed-filter-mode-switch" role="group" aria-label={&group_label}>
            <button ..&simple_attrs>{&simple_label}</button>
            <button ..&adv_attrs>{&adv_label}</button>
        </div>
    });
}

fn mode_btn_attrs(action: &str, mode: &str, active: bool) -> AttrBag {
    let mut attrs = AttrBag::new()
        .class("kxed-filter-mode-btn")
        .attr("type", "button")
        .aria("pressed", if active { "true" } else { "false" })
        .data("livecell-click", action)
        .data(
            "livecell-params",
            serde_json::json!([FILTER_MODE, mode]).to_string(),
        );
    if active {
        attrs = attrs.data("kxed-active", "true");
    }
    attrs
}
