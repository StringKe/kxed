//! 筛选区的三种排布：折叠面板（缺省）、栅格查询表单与一行浮层筛选标签。三者共用同一组 `TableFilter` 与同一份 `TableState`，筛选值走同一条 URL 与 wire 路径，排布只决定怎么呈现与何时生效。

mod light;
mod query;

pub(crate) use light::render as render_light;
pub(crate) use query::{
    render as render_query, scope_attrs as query_scope_attrs, trigger as render_query_trigger,
    write_scope_state as write_query_scope_state,
};

use super::{PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind};
use crate::sdui::table::state::{TableState, FILTER_SUBMIT};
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
}

/// 查询表单折叠时缺省显示的筛选项数。
pub const DEFAULT_VISIBLE_FILTERS: usize = 3;

/// 筛选区的全部界面文案。缺省按 page 的语言取 `sdui-*` 内置文案，产品可以整组替换。
pub struct FilterTexts {
    /// 面板标题，同时是查询表单与浮层筛选区的可访问名称。
    pub label: Closure<String>,
    pub clear_all: Closure<String>,
    /// 浮层筛选单项清除按钮的文字，读屏名称是「文字 + 字段名」。
    pub clear: Closure<String>,
    pub submit: Closure<String>,
    pub reset: Closure<String>,
    pub apply: Closure<String>,
    pub expand: Closure<String>,
    pub collapse: Closure<String>,
    /// 窄屏筛选抽屉的关闭按钮名称。
    pub close: Closure<String>,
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

/// 一次筛选区渲染的只读上下文，表格与独立筛选组件各自组装一份。
pub(crate) struct FilterArea<'a> {
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub filters: &'a [Box<dyn TableFilter>],
    pub texts: &'a FilterTexts,
    pub visible: usize,
    /// 窄屏的「筛选」入口是否随查询表单一起渲染。表格把它放进工具条，与搜索框同排；独立筛选区没有工具条。
    pub trigger: bool,
}

impl<'a> FilterArea<'a> {
    fn prepared(&self, filter: &dyn TableFilter) -> PreparedFilter<'a> {
        PreparedFilter::new(self.state, self.ctx, filter.keys())
    }

    fn text(&self, text: &Closure<String>) -> String {
        text.get(&self.ctx)
    }

    /// DOM id 的前缀。表名已经是 URL 与 field path 安全的标识符，可以直接拼进 id。
    fn id(&self, part: &str) -> String {
        format!("kxed-{part}-{}", self.state.table())
    }
}

/// 一个筛选项：可见标题加控件，与折叠面板同一种结构。
fn write_field(
    label: &str,
    hidden: bool,
    write_control: impl FnOnce(&mut RenderSink<'_>),
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new().class(ElementKind::FIELD.default_classes());
    if hidden {
        attrs = attrs.bool_attr("hidden", true);
    }
    let label_attrs = AttrBag::new().class(ElementKind::LABEL.default_classes());
    sink.buf.push_static("<div");
    attrs.write_to(sink.buf);
    sink.buf.push_static("><span");
    label_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</span>");
    write_control(sink);
    sink.buf.push_static("</div>");
}

/// 发一次提交或重置动作的按钮。动作走 delegated click，浏览器在发出之前先把还在静默期的草稿送出。
/// 主次对比只靠颜色：提交是主色 filled，重置是中性 default，两者同为 filled 外形。
fn write_action_button(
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
    let attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(color.class())
        .attr("type", "button")
        .data("livecell-click", area.state.filters_action())
        .data("livecell-params", serde_json::json!([param]).to_string());
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</button>");
}

fn write_submit_button(area: &FilterArea<'_>, label: &str, sink: &mut RenderSink<'_>) {
    write_action_button(area, label, FILTER_SUBMIT, true, sink);
}
