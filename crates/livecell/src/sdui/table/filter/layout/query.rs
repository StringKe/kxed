//! 栅格查询表单：控件写草稿，「查询」并进查询；折叠项带 `hidden` 留在 DOM，生效的筛选不会消失。
//! 窄屏收成底部抽屉，开合复用 `kxedDrawer` 在前端即时生效再回传，服务端渲染不会把已打开的抽屉改回收起。
//! 完整行为见 `plugins/livecell/sdui/docs/SDUI.md` 的查询表单一节。

use super::{action_button, field, filter_layout_style, submit_button, FilterArea};
use crate::sdui::overlay::drawer_field;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::table::state::FILTER_RESET;
use crate::sdui::value::boolean_state;
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

const PANEL_REF: &str = "kxedDrawerPanel";
const TRIGGER_REF: &str = "kxedDrawerTrigger";
const STATE_REF: &str = "kxedDrawerState";
const OPEN_ATTRIBUTE: &str = "kxedOpen() ? 'true' : 'false'";

/// 抽屉与遮罩的进出场：起止态与过渡写在 filter-layout.css，Alpine 按这组 class 分阶段挂上。
const TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-query-enter"),
    ("x-transition:enter-start", "kxed-query-hidden"),
    ("x-transition:leave", "kxed-query-leave"),
    ("x-transition:leave-end", "kxed-query-hidden"),
];

/// 开合写在 `x-show` 上而不是自己绑的属性上：服务端 morph 会把绑定的属性改回渲染时的值，而 Alpine 的 `x-show` 状态 morph 会保留。宽屏下抽屉不受它管，由 CSS 常显。
/// 服务端按 store 里的开合渲染 `x-cloak`：打开期间的 morph 不会把已显示的抽屉重新盖住。
fn shown(element: HtmlDiv, open: bool) -> HtmlDiv {
    let element = element.attr("x-show", "kxedOpen()");
    let element = if open {
        element
    } else {
        element.attr("x-cloak", "")
    };
    TRANSITION
        .into_iter()
        .fold(element, |element, (name, value)| element.attr(name, value))
}

fn sheet_path(area: &FilterArea<'_>) -> String {
    drawer_field(&format!("{}-filters", area.state.table()))
}

fn sheet_open(area: &FilterArea<'_>) -> bool {
    boolean_state(area.ctx.get(&sheet_path(area))).unwrap_or(false)
}

pub(crate) fn render(area: &FilterArea<'_>) -> Option<Html> {
    if area.filters.is_empty() {
        return None;
    }
    let open = area.state.is_filters_open();
    let collapsible = area.filters.len() > area.visible;
    let id = area.id("query-filter");
    let mut form = shown(
        HtmlDiv::new()
            .id(&id)
            .class(ElementKind::QUERY_FILTER.default_classes())
            .role("search")
            .aria("label", area.text(&area.texts.label)),
        sheet_open(area),
    )
    .tabindex(-1)
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape", "kxedEscape($event)")
    .data(
        "livecell-key",
        format!("query-filter:{}", area.state.table()),
    )
    .child(head(area));
    for (index, filter) in area.filters.iter().enumerate() {
        let prepared = area.prepared(&**filter).drafting();
        let folded = collapsible && !open && index >= area.visible;
        form = form.child(
            field(&filter.label(&area.ctx), filter.control(&prepared))
                .hidden(folded)
                .to_html(),
        );
    }
    let mut actions = HtmlDiv::new()
        .class(ElementKind::QUERY_FILTER_ACTIONS.default_classes())
        .child(action_button(
            area,
            &area.text(&area.texts.reset),
            FILTER_RESET,
            false,
        ))
        .child(submit_button(area, &area.text(&area.texts.submit)));
    if collapsible {
        actions = actions.child(toggle(area, &id, open));
    }
    let form = form.child(actions).to_html();
    let sheet = Html::fragment([backdrop(area), form]);
    let sheet = if area.trigger {
        scope(area, HtmlDiv::new().class("kxed-query-filter-scope"))
            .children([trigger(area), sheet])
            .to_html()
    } else {
        sheet
    };
    Some(sheet.style(filter_layout_style()))
}

/// 窄屏抽屉的开合作用域。作用域元素同时包住工具条里的「筛选」按钮与抽屉本身：表格把它写在表格外壳上，独立筛选区另包一层 `display: contents` 的容器。
/// 开合存在 field store 的 `$drawer.<表名>-filters`，与 Drawer 同一份机制，重挂与 morph 之后开合原样恢复。
pub(crate) fn scope(area: &FilterArea<'_>, element: HtmlDiv) -> HtmlDiv {
    let path = sheet_path(area);
    let open = sheet_open(area);
    let options = serde_json::json!({"path": path, "open": open, "live": true});
    let action = serde_json::to_string(&area.state.filters_action()).expect("action serializes");
    element
        .attr("x-data", format!("kxedDrawer({options})"))
        .attr("x-effect", "kxedSync()")
        .attr(
            "x-on:kxed:message-completed.dot.window",
            format!("kxedCompleted($event, {action})"),
        )
        .child(
            HtmlInput::new()
                .r#type("hidden")
                .value(if open { "true" } else { "false" })
                .attr("x-ref", STATE_REF)
                .data("livecell-model", format!("field:{path}"))
                .data("livecell-debounce", "0"),
        )
}

/// 窄屏工具条里的「筛选」入口，按钮上的数字是已经生效的筛选条数。宽屏下 CSS 把它收起。
pub(crate) fn trigger(area: &FilterArea<'_>) -> Html {
    let active = area
        .filters
        .iter()
        .filter(|filter| filter.summary(&area.prepared(&***filter)).is_some())
        .count();
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class("kxed-query-filter-trigger")
        .r#type("button")
        .aria("haspopup", "dialog")
        .aria("controls", area.id("query-filter"))
        .aria("expanded", if sheet_open(area) { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", OPEN_ATTRIBUTE)
        .child(Html::text(&area.text(&area.texts.label)));
    if active > 0 {
        button = button.child(
            HtmlSpan::new()
                .class("kxed-query-filter-count")
                .child(Html::text(&active.to_string())),
        );
    }
    button.to_html().style(filter_layout_style())
}

/// 抽屉标题行与关闭按钮，宽屏下 CSS 把它收起。
fn head(area: &FilterArea<'_>) -> Html {
    HtmlDiv::new()
        .class("kxed-query-filter-head")
        .child(
            HtmlSpan::new()
                .class("kxed-query-filter-title")
                .child(Html::text(&area.text(&area.texts.label))),
        )
        .child(
            HtmlButton::new()
                .class("kxed-close-button")
                .class(Color::Default.class())
                .r#type("button")
                .aria("label", area.text(&area.texts.close))
                .attr("x-on:click", "kxedSet(false)")
                .child(crate::sdui::close_icon()),
        )
        .to_html()
}

/// 抽屉打开时盖住页面的遮罩，点它收起抽屉。
fn backdrop(area: &FilterArea<'_>) -> Html {
    shown(HtmlDiv::new(), sheet_open(area))
        .class("kxed-query-filter-backdrop")
        .attr("x-on:click", "kxedSet(false)")
        .to_html()
}

/// 展开按钮写绝对的布尔值而不是切换意图，重挂回放与连点都落在同一个结论上。
fn toggle(area: &FilterArea<'_>, controls: &str, open: bool) -> Html {
    let label = if open {
        area.text(&area.texts.collapse)
    } else {
        area.text(&area.texts.expand)
    };
    HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Primary.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .r#type("button")
        .aria("expanded", if open { "true" } else { "false" })
        .aria("controls", controls)
        .data("livecell-update", area.state.filters_open_target())
        .data("livecell-update-value", (!open).to_string())
        .child(Html::text(&label))
        .to_html()
}
