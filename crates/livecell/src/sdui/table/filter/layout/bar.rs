//! 顶部单行筛选栏：和搜索框、列设置同在工具条一行，基础筛选常显且改动即生效，次高频筛选与业务高级搜索共用一个右侧抽屉、攒草稿后应用。
//! 36rem 以下基础筛选也进这个抽屉（底部弹出），栏里只留「筛选」键。

use super::query_drawer::{drawer_scope_attrs, scope_attrs, write_scope_state};
use super::{
    FilterArea, NARROW_ONLY, WIDE_ONLY, filter_advanced_style, filter_layout_style, modal,
    sheet_only, write_action_button, write_draft_fields, write_hinted_field, write_sheet_basic,
    write_sized_label, write_sized_title, write_submit_button,
};
use crate::sdui::icons;
use crate::sdui::overlay::{drawer_field, mark_open};
use crate::sdui::schema::{ElementKind, Variant};
use crate::sdui::table::filter::{AdvancedSearch, AdvancedSearchPresentation, TableFilter};
use crate::sdui::table::state::FILTER_RESET;
use crate::sdui::value::boolean_state;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

const PANEL_REF: &str = "kxedDrawerPanel";
/// 面板打开时背景停用，`kxedDrawer` 按这个 ref 找到遮罩并让它保持可点。
pub(super) const BACKDROP_REF: &str = "kxedDrawerBackdrop";
const TRIGGER_REF: &str = "kxedDrawerTrigger";

pub(super) const DRAWER_TRANSITION: [(&str, &str); 4] = [
    ("x-transition:enter", "kxed-bar-drawer-enter"),
    ("x-transition:enter-start", "kxed-bar-drawer-enter-start"),
    ("x-transition:leave", "kxed-bar-drawer-leave"),
    ("x-transition:leave-end", "kxed-bar-drawer-leave-end"),
];

fn drawer_shown(attrs: AttrBag, open: bool) -> AttrBag {
    let attrs = attrs.attr("x-show", "kxedOpen()");
    let attrs = if open {
        attrs
    } else {
        attrs.attr("x-cloak", "")
    };
    DRAWER_TRANSITION
        .into_iter()
        .fold(attrs, |attrs, (name, value)| attrs.attr(name, value))
}

fn drawer_open(area: &FilterArea<'_>) -> bool {
    let path = drawer_field(&format!("{}-filters", area.state.table()));
    boolean_state(area.ctx.get(&path)).unwrap_or(false)
}

pub(crate) fn render(area: &FilterArea<'_>, sink: &mut RenderSink<'_>) -> bool {
    if area.filters.is_empty() && !area.show_advanced_modal() {
        return false;
    }
    crate::sdui::bundles::push_sdui_components(sink);
    push_style(sink, filter_layout_style());
    push_style(sink, filter_advanced_style());

    let explicit_advanced = area.has_explicit_advanced();
    let basic_filters: Vec<&dyn TableFilter> = area
        .filters
        .iter()
        .filter(|f| !explicit_advanced || !f.is_advanced())
        .map(|f| &**f)
        .collect();
    let advanced_filters: Vec<&dyn TableFilter> = if explicit_advanced {
        area.filters
            .iter()
            .filter(|f| f.is_advanced())
            .map(|f| &**f)
            .collect()
    } else {
        Vec::new()
    };
    // 同时有 `.advanced(..)` 筛选和业务高级搜索时并成一个入口、一个面板，筛选排在业务表单前面。
    let merged = area
        .advanced_search
        .filter(|search| !search.is_empty())
        .filter(|search| search.current_presentation() != AdvancedSearchPresentation::Inline);
    let filters = BarFilters {
        sheet_basic: basic_filters
            .iter()
            .copied()
            .filter(|f| f.has_draft())
            .collect(),
        basic: basic_filters,
        advanced: advanced_filters,
    };
    let has_drawer = merged.is_none()
        && !(sheet_only(area, &filters.sheet_basic).is_empty() && filters.advanced.is_empty());
    let mut scope = AttrBag::new().class("kxed-bar-filter-scope");
    if has_drawer {
        // 没有高级筛选时抽屉只在窄屏出现，宽屏不能按模态拦 Escape 与 Tab。
        scope = if filters.advanced.is_empty() {
            scope_attrs(area, scope)
        } else {
            drawer_scope_attrs(area, scope, None)
        };
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if has_drawer {
            write_scope_state(area, s);
        }
        write_bar(area, &filters, has_drawer, merged, s);
        if has_drawer {
            write_drawer(area, &filters, s);
        }
    });
    sink.render(crate::view! {
        <div ..&scope>{&body}</div>
    });
    true
}

struct BarFilters<'a> {
    basic: Vec<&'a dyn TableFilter>,
    /// `basic` 里能绑草稿、窄屏收进抽屉的部分。
    sheet_basic: Vec<&'a dyn TableFilter>,
    advanced: Vec<&'a dyn TableFilter>,
}

fn write_bar(
    area: &FilterArea<'_>,
    filters: &BarFilters<'_>,
    has_drawer: bool,
    merged: Option<&AdvancedSearch>,
    sink: &mut RenderSink<'_>,
) {
    let bar_id = area.id("bar-filter");
    // 主行不挂 `data-kxed-filter-form`：挂了之后在主行按回车会点到嵌在栏内的高级面板的「应用」，把没确认的草稿一起提交。
    let mut bar_attrs = AttrBag::new()
        .id(&bar_id)
        .class("kxed-bar-filter")
        .role("search")
        .aria("label", area.text(&area.texts.label))
        .data("livecell-key", format!("bar-filter:{}", area.state.table()));
    if let Some(cols) = area.columns.filter(|c| *c > 0) {
        bar_attrs = bar_attrs.data("columns", cols.to_string());
    }
    let adv_active = filters
        .advanced
        .iter()
        .filter(|f| f.summary(&area.prepared(**f)).is_some())
        .count();
    let fields_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        for filter in &filters.basic {
            let prepared = area.prepared(*filter).label_as_placeholder();
            let label = filter.label(&area.ctx);
            let hint = filter.placeholder_hint(&area.ctx);
            let control = |inner: &mut RenderSink<'_>| filter.control(&prepared, inner);
            write_hinted_field(&label, hint.as_deref(), !filter.has_draft(), control, s);
        }
    });
    // 没有基础筛选时栏里只剩高级入口，「重置」在面板底部。
    let has_fields = !filters.basic.is_empty();
    let actions_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if has_fields {
            write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
        }
        if has_drawer {
            write_drawer_trigger(area, adv_active, filters.advanced.is_empty(), s);
        }
        if let Some(search) = merged {
            modal::render_with(area, search, &filters.sheet_basic, &filters.advanced, s);
        } else if area.show_advanced_modal()
            && let Some(search) = area.advanced_search
        {
            modal::render(area, search, s);
        }
    });
    sink.render(crate::view! {
        <div ..&bar_attrs>
            @if has_fields {
                <div class="kxed-bar-filter-fields">{&fields_view}</div>
            }
            <div class="kxed-bar-filter-actions">{&actions_view}</div>
        </div>
    });
}

/// 一个按钮、两份文字与条数：宽屏是高级入口，窄屏是全部筛选的入口。`narrow_only` 时宽屏没有它。
fn write_drawer_trigger(
    area: &FilterArea<'_>,
    adv_active: usize,
    narrow_only: bool,
    sink: &mut RenderSink<'_>,
) {
    let open = drawer_open(area);
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Variant::Default.class())
        .class("kxed-bar-filter-advanced-trigger")
        .attr("type", "button")
        .aria("haspopup", "dialog")
        .aria("controls", area.id("bar-filter-drawer"))
        .aria("expanded", if open { "true" } else { "false" })
        .attr("x-ref", TRIGGER_REF)
        .attr("x-on:click", "kxedSet(true)")
        .attr("x-bind:aria-expanded", "kxedOpen() ? 'true' : 'false'");
    if adv_active > 0 {
        attrs = attrs.data("kxed-active", "true");
    }
    if narrow_only {
        attrs = attrs.class("kxed-bar-filter-narrow-only");
    }
    let icon = icons::filter();
    let labels = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        if !narrow_only {
            let advanced = area.text(&area.texts.advanced);
            write_sized_label(WIDE_ONLY, &advanced, adv_active, s);
        }
        let filters = area.text(&area.texts.label);
        write_sized_label(NARROW_ONLY, &filters, area.active_count(), s);
    });
    sink.render(crate::view! {
        <button ..&attrs>{&icon}{&labels}</button>
    });
}

fn write_drawer(area: &FilterArea<'_>, filters: &BarFilters<'_>, sink: &mut RenderSink<'_>) {
    let open = drawer_open(area);
    let narrow_only = filters.advanced.is_empty();
    let mut backdrop_attrs = drawer_shown(AttrBag::new(), open)
        .class("kxed-bar-filter-backdrop")
        .attr("x-on:click", "kxedSet(false)")
        .attr("x-ref", BACKDROP_REF);
    let drawer_id = area.id("bar-filter-drawer");
    let title_id = format!("{drawer_id}-title");
    let mut drawer_attrs = drawer_shown(
        AttrBag::new()
            .id(&drawer_id)
            .class("kxed-bar-filter-drawer")
            .tabindex(-1)
            .role("dialog")
            .aria("modal", "true")
            .aria("labelledby", &title_id),
        open,
    )
    .attr("x-ref", PANEL_REF)
    .attr("x-on:keydown.escape.window", "kxedEscape($event)")
    .attr("x-on:keydown.tab.window", "kxedTrap($event)")
    .data("kxed-filter-form", "")
    .data(
        "livecell-key",
        format!("bar-filter-drawer:{}", area.state.table()),
    );
    drawer_attrs = mark_open(drawer_attrs, open);
    if narrow_only {
        backdrop_attrs = backdrop_attrs.class("kxed-bar-filter-narrow-only");
        drawer_attrs = drawer_attrs.class("kxed-bar-filter-narrow-only");
    }
    let title_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        let filters = area.text(&area.texts.label);
        if narrow_only {
            // `view!` 按值捕获，闭包要能重复调用，这里只交出引用。
            let id = title_id.as_str();
            s.render(crate::view! {
                <span class="kxed-bar-filter-drawer-title" id={id}>{&filters}</span>
            });
        } else {
            let advanced = area.text(&area.texts.advanced);
            let class = "kxed-bar-filter-drawer-title";
            write_sized_title(class, &title_id, &advanced, &filters, s);
        }
    });
    let close = crate::sdui::close_button(
        area.text(&area.texts.close),
        crate::sdui::Size::Md,
        crate::sdui::CloseVariant::Subtle,
        AttrBag::new().attr("x-on:click", "kxedSet(false)"),
    );
    let body_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_sheet_basic(area, &filters.sheet_basic, s);
        write_draft_fields(area, &filters.advanced, s);
    });
    let footer_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        write_action_button(area, &area.text(&area.texts.reset), FILTER_RESET, false, s);
        write_submit_button(area, &area.text(&area.texts.submit), s);
    });
    sink.render(crate::view! {
        <div ..&backdrop_attrs></div>
        <div ..&drawer_attrs>
            <div class="kxed-bar-filter-drawer-head">
                {&title_view}
                {&close}
            </div>
            <div class="kxed-bar-filter-drawer-body">{&body_view}</div>
            <div class="kxed-bar-filter-drawer-footer">{&footer_view}</div>
        </div>
    });
}
