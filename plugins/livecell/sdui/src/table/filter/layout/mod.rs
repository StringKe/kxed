//! 筛选区的三种排布：折叠面板（缺省）、栅格查询表单与一行浮层筛选标签。三者共用同一组
//! `TableFilter` 与同一份 `TableState`，筛选值走同一条 URL 与 wire 路径，排布只决定怎么呈现与何时生效。

mod light;
mod query;

pub(crate) use light::render as render_light;
pub(crate) use query::render as render_query;

use super::{PreparedFilter, TableFilter};
use crate::schema::{Closure, ClosureCtx, Color, ElementKind, Variant};
use crate::table::state::{TableState, FILTER_SUBMIT};
use crate::{Html, HtmlButton, HtmlDiv, HtmlSpan, Style, ToHtml};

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

/// 筛选区的全部界面文案。缺省是英文，产品按自己的语言整组替换。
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
}

impl Default for FilterTexts {
    fn default() -> Self {
        let text = |value: &str| Closure::value(value.to_string());
        Self {
            label: text("Filters"),
            clear_all: text("Clear filters"),
            clear: text("Clear"),
            submit: text("Search"),
            reset: text("Reset"),
            apply: text("Apply"),
            expand: text("Expand"),
            collapse: text("Collapse"),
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
    crate::style!(file: "assets/filter-layout.css")
}

/// 一次筛选区渲染的只读上下文，表格与独立筛选组件各自组装一份。
pub(crate) struct FilterArea<'a> {
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub filters: &'a [Box<dyn TableFilter>],
    pub texts: &'a FilterTexts,
    pub visible: usize,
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
fn field(label: &str, control: Html) -> HtmlDiv {
    HtmlDiv::new()
        .class(ElementKind::FIELD.default_classes())
        .child(
            HtmlSpan::new()
                .class(ElementKind::LABEL.default_classes())
                .child(Html::text(label)),
        )
        .child(control)
}

/// 发一次提交或重置动作的按钮。动作走 delegated click，浏览器在发出之前先把还在静默期的草稿送出。
fn action_button(area: &FilterArea<'_>, label: &str, param: &str, primary: bool) -> Html {
    let (color, variant) = if primary {
        (Color::Primary, Variant::Filled)
    } else {
        (Color::Gray, Variant::Outlined)
    };
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(color.class())
        .r#type("button")
        .data("livecell-click", area.state.filters_action())
        .data("livecell-params", serde_json::json!([param]).to_string())
        .child(Html::text(label));
    if let Some(class) = variant.class() {
        button = button.class(class);
    }
    button.to_html()
}

fn submit_button(area: &FilterArea<'_>, label: &str) -> Html {
    action_button(area, label, FILTER_SUBMIT, true)
}
