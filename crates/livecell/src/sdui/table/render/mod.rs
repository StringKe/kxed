//! 表格渲染：工具条、批量操作条、表格本体、汇总行与分页条。渲染是同步的，取数只发生在 mount 与 event，这里只把已经取回的一页记录写成 HTML。

mod action_bar;
mod body;
mod empty;
mod fixed;
mod head;
mod head_groups;
mod hooks;
mod pagination;
mod summary;
mod tabs;
mod toolbar;

use super::column::{css_length, Column, ColumnFixed, TableColumn};
use super::component::Table;
use super::query::TableDensity;
use super::state::{RowCheckState, TableState};
use crate::hooks::TableHook;
use crate::sdui::action_bar::ActionBarPosition;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{push_assets, push_style, AttrBag, AttrBagExt, HtmlBuffer, RenderSink, Style};
use fnv::FnvHashMap;
use std::collections::HashSet;

/// 树形、展开行、密度、固定列与加载遮罩的样式。只在渲染表格时挂上，没有表格的页面不加载它。
pub fn table_view_style() -> Style {
    crate::sdui::style!(file: "assets/table-view.css")
}

/// 每列在表级一次性预计算的 `<td>` 静态属性元数据，行渲染热循环直接借用。
pub(super) struct ColumnRenderMeta {
    pub td_open_prefix: String,
    pub static_style_attr: String,
    pub has_dynamic_attrs: bool,
}

impl ColumnRenderMeta {
    fn compute(column: &Column, sticky: &fixed::Sticky) -> Self {
        let mut static_class = String::from(column.cell_kind.default_classes());
        if column.narrow_hidden {
            if !static_class.is_empty() {
                static_class.push(' ');
            }
            static_class.push_str("kxed-col-narrow-hidden");
        }
        for class in &sticky.classes {
            if !class.is_empty() {
                if !static_class.is_empty() {
                    static_class.push(' ');
                }
                static_class.push_str(class);
            }
        }
        let mut td_buf = HtmlBuffer::with_capacity(static_class.len() + 48);
        td_buf.push_static("<td class=\"");
        td_buf.push_attr_escaped(&static_class);
        td_buf.push_static("\"");
        if column.wrap {
            td_buf.push_static(" data-wrap=\"true\"");
        }
        if let Some(pin) = sticky.pin {
            td_buf.push_static(" data-pin=\"");
            td_buf.push_static(pin.as_str());
            td_buf.push_static("\"");
        }
        let mut declarations = column.box_style();
        for decl in column.static_text_style() {
            declarations.push(decl.to_string());
        }
        declarations.extend(sticky.style.iter().cloned());
        let static_style_attr = if declarations.is_empty() {
            String::new()
        } else {
            let joined = declarations.join(";");
            let mut sb = HtmlBuffer::with_capacity(joined.len());
            sb.push_attr_escaped(&joined);
            sb.into_string()
        };
        Self {
            td_open_prefix: td_buf.into_string(),
            static_style_attr,
            has_dynamic_attrs: !column.extra_classes.is_empty()
                || column.color.is_some()
                || !column.extra_attributes.is_empty(),
        }
    }
}

/// 预渲染的行级静态 HTML 前缀块，避免千行循环内重复转义固定属性。
pub(super) struct RowTemplates {
    pub select_unchecked: String,
    pub select_checked: String,
    pub select_mixed: String,
    pub tree_toggle_open: String,
    pub tree_toggle_closed: String,
}

impl RowTemplates {
    fn build(
        selectable: bool,
        tree: bool,
        row_labels: &fixed::RowLabels,
        selected_target: &str,
        expanded_target: &str,
    ) -> Self {
        let mut select_unchecked = String::new();
        let mut select_checked = String::new();
        let mut select_mixed = String::new();
        if selectable {
            let make_select = |checked: bool, mixed: bool| {
                let mut b = HtmlBuffer::with_capacity(220);
                b.push_static("<input class=\"");
                b.push_raw(ElementKind::CHECKBOX.default_classes());
                b.push_static("\"");
                if tree && mixed {
                    b.push_static(" aria-checked=\"mixed\"");
                }
                b.push_static(" aria-label=\"");
                b.push_attr_escaped(&row_labels.select_row);
                b.push_static("\"");
                if checked {
                    b.push_static(" checked");
                }
                if tree {
                    if mixed {
                        b.push_static(" data-livecell-indeterminate=\"\"");
                    }
                    b.push_static(" data-livecell-optimistic=\"false\" data-livecell-update=\"");
                    b.push_attr_escaped(selected_target);
                    b.push_static("\"");
                } else {
                    b.push_static(" data-livecell-events=\"change\" data-livecell-model=\"");
                    b.push_attr_escaped(selected_target);
                    b.push_static("\" data-livecell-value=\"array\"");
                }
                b.into_string()
            };
            select_unchecked = make_select(false, false);
            select_checked = make_select(true, false);
            if tree {
                select_mixed = make_select(false, true);
            }
        }
        let mut tree_toggle_open = String::new();
        let mut tree_toggle_closed = String::new();
        if tree {
            let make_toggle = |open: bool, label: &str| {
                let mut b = HtmlBuffer::with_capacity(200);
                b.push_static("<button class=\"");
                b.push_raw(ElementKind::TABLE_TREE_TOGGLE.default_classes());
                b.push_static("\" type=\"button\" aria-expanded=\"");
                b.push_static(if open { "true" } else { "false" });
                b.push_static("\" aria-label=\"");
                b.push_attr_escaped(label);
                b.push_static("\" data-livecell-update=\"");
                b.push_attr_escaped(expanded_target);
                b.push_static("\"");
                b.into_string()
            };
            tree_toggle_open = make_toggle(true, &row_labels.collapse);
            tree_toggle_closed = make_toggle(false, &row_labels.expand);
        }
        Self {
            select_unchecked,
            select_checked,
            select_mixed,
            tree_toggle_open,
            tree_toggle_closed,
        }
    }
}

/// 一次渲染共享的只读上下文。
pub(super) struct Frame<'a> {
    pub table: &'a Table,
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub columns: Vec<&'a dyn TableColumn>,
    pub col_meta: Vec<ColumnRenderMeta>,
    pub selected: Vec<String>,
    pub check_states: FnvHashMap<&'a str, RowCheckState>,
    pub loaded_count: usize,
    pub all_selected: bool,
    pub any_selected: bool,
    /// 刚新增、需要高亮一次的行 key。
    pub added: HashSet<String>,
    /// 本表在 field store 里的命名空间，行内编辑路径以它为前缀。
    pub field_root: String,
    pub selected_target: String,
    pub details_target: String,
    pub tree_indent: &'a str,
    pub tree: bool,
    pub reorderable: bool,
    pub(in crate::sdui::table::render) fixed: fixed::FixedLayout,
    pub stack_title: Option<usize>,
    pub header_labels: Vec<String>,
    pub(in crate::sdui::table::render) row_labels: fixed::RowLabels,
    pub(in crate::sdui::table::render) row_templates: RowTemplates,
}

impl Frame<'_> {
    /// 表格总列数，空态与错误态的 colspan 用它铺满整行。
    pub fn span(&self) -> u32 {
        u32::try_from(self.columns.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.leading())
            .saturating_add(u32::from(self.table.rows.actions.is_some()))
    }

    /// 数据列之前还有几列：拖拽把手、展开按钮与行选择各占一列，按这个顺序排列。
    pub fn leading(&self) -> u32 {
        u32::from(self.table.rows.selectable)
            + u32::from(self.reorderable)
            + u32::from(self.is_expandable())
    }

    /// 堆叠成卡片时做标题的列：第一个窄屏仍显示的数据列。
    pub fn stack_title(&self) -> Option<usize> {
        self.stack_title
    }

    pub fn header_label(&self, position: usize) -> &str {
        self.header_labels.get(position).map_or("", String::as_str)
    }

    pub fn is_expandable(&self) -> bool {
        self.table.view.expand.is_some()
    }

    /// 本表是否有任何一列声明了汇总。没有的话连 `<tfoot>` 都不出现。
    pub fn has_summary(&self) -> bool {
        self.columns
            .iter()
            .any(|column| column.column().summary.is_some())
    }

    pub fn density(&self) -> TableDensity {
        self.state
            .query()
            .density()
            .unwrap_or(self.table.view.density)
    }
}

pub(super) fn render(table: &Table, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let selected = table.state.selected(ctx);
    let summary = table.state.selection_summary(&selected);
    let columns = visible_columns(table, ctx);
    let tree = table.state.is_tree();
    let reorderable = table.rows.reorderable.get(ctx);
    let expandable = table.view.expand.is_some();
    let leading = u32::from(table.rows.selectable) + u32::from(reorderable) + u32::from(expandable);
    let fixed = fixed::FixedLayout::compute(table, &table.state, &columns, leading);
    let col_meta = columns
        .iter()
        .enumerate()
        .map(|(pos, col)| ColumnRenderMeta::compute(col.column(), &fixed.sticky_cols[pos]))
        .collect();
    let stack_title = columns
        .iter()
        .position(|column| !column.column().narrow_hidden);
    let header_labels = columns
        .iter()
        .map(|column| column.column().header_label(ctx))
        .collect();
    let row_labels = fixed::RowLabels::compute(table, ctx, tree, reorderable);
    let estimated_bytes = 2048
        + summary
            .visible_rows
            .saturating_mul(440 + columns.len().saturating_mul(240));
    sink.buf.reserve(estimated_bytes);
    let selected_target = if table.rows.selectable {
        table.state.selected_target()
    } else {
        String::new()
    };
    let expanded_target = if tree {
        table.state.expanded_target()
    } else {
        String::new()
    };
    let details_target = if expandable {
        table.state.details_target()
    } else {
        String::new()
    };
    let row_templates = RowTemplates::build(
        table.rows.selectable,
        tree,
        &row_labels,
        &selected_target,
        &expanded_target,
    );
    let tree_indent = css_length(&table.view.tree_indent).unwrap_or("1.25rem");
    let frame = Frame {
        table,
        state: &table.state,
        ctx: *ctx,
        columns,
        col_meta,
        selected,
        check_states: summary.check_states,
        loaded_count: summary.loaded_count,
        all_selected: summary.all_selected,
        any_selected: summary.any_selected,
        added: table
            .rows
            .added
            .as_ref()
            .map_or_else(HashSet::new, |keys| keys.get(ctx).into_iter().collect()),
        field_root: table.state.field_root(),
        selected_target,
        details_target,
        tree_indent,
        tree,
        reorderable,
        fixed,
        stack_title,
        header_labels,
        row_labels,
        row_templates,
    };

    hooks::render(&frame, TableHook::WrapBefore, sink);

    let mut wrap_attrs = AttrBag::new()
        .class(ElementKind::TABLE_WRAP.default_classes())
        .data("livecell-key", format!("table:{}", frame.state.table()));
    if table.rows.selectable {
        // 行选择按最近的 data-livecell-field 收集 array 形状，选中框分散在各行，承载它的元素必须包住整张表。
        wrap_attrs = wrap_attrs.data("livecell-field", frame.state.selected_path());
    }
    if frame.state.status().is_loading() && !frame.state.records().is_empty() {
        wrap_attrs = wrap_attrs.aria("busy", "true");
    }
    if frame.reorderable {
        wrap_attrs = wrap_attrs.data("livecell-reorder", frame.state.reorder_action());
    }
    wrap_attrs = toolbar::query_wrap_attrs(&frame, wrap_attrs);

    let wrap_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        toolbar::write_query_wrap_state(&frame, s);
        hooks::render(&frame, TableHook::TabsBefore, s);
        tabs::render(&frame, s);
        hooks::render(&frame, TableHook::TabsAfter, s);
        toolbar::query_form(&frame, s);
        toolbar::render(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsBefore, s);
        toolbar::indicators(&frame, s);
        hooks::render(&frame, TableHook::FilterIndicatorsAfter, s);
        action_bar::render(&frame, ActionBarPosition::Top, s);
        hooks::render(&frame, TableHook::ContentBefore, s);
        scroll_region(&frame, s);
        hooks::render(&frame, TableHook::ContentAfter, s);
        action_bar::render(&frame, ActionBarPosition::Bottom, s);
        if frame.table.rows.selectable {
            selection_stats(s);
        }
        hooks::render(&frame, TableHook::PaginationBefore, s);
        pagination::render(&frame, s);
    });
    sink.render(crate::view! {
        <div ..&wrap_attrs>{&wrap_body}</div>
    });

    push_assets(sink, &table.assets);
    if !table.state.records().is_empty() {
        for column in &frame.columns {
            push_assets(sink, &column.column().assets);
        }
    }
    push_style(sink, table_view_style());
    if table.view.stack_narrow {
        push_style(sink, crate::sdui::style!(file: "assets/table-stack.css"));
    }

    hooks::render(&frame, TableHook::WrapAfter, sink);
}

/// 横向滚动与固定表头都在这个区域里发生。能横向滚动时 Alpine 按滚动位置标出两侧阴影，固定列只有在确实被内容压住的那一侧才显示阴影。
fn scroll_region(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let view = &frame.table.view;
    let label = frame.table.caption.as_ref().map_or_else(
        || frame.ctx.sdui("sdui-table"),
        |caption| caption.get(&frame.ctx),
    );
    let mut region = AttrBag::new()
        .class("kxed-table-scroll")
        .role("region")
        .aria("label", label)
        .tabindex(0);
    let height = view.max_height.as_deref().and_then(css_length);
    if let Some(height) = height {
        region = region.attr("style", format!("max-height:{height}"));
    }
    let horizontal = view.min_width.is_some()
        || frame.has_fixed()
        || (view.scroll_x_enabled && frame.columns.len() >= 6);
    if horizontal || height.is_some() {
        region = region.data("overflow", "auto");
    }
    if horizontal {
        region = region
            .attr("x-data", "kxedScrollShadow()")
            .attr("x-on:scroll.passive", "sync($el)")
            .attr("x-on:resize.window", "sync($el)")
            .attr("x-bind:data-shadow-start", "start")
            .attr("x-bind:data-shadow-end", "end");
        if frame.has_content_sized_actions() {
            region = region.attr("x-bind:style", "actions");
        }
    }
    let content = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        table_element(frame, s);
    });
    sink.render(crate::view! {
        <div ..&region>{&content}</div>
    });
}

/// 这一次渲染要出现哪些列：先看列自己的 `visible`，再看列显隐开关，最后按列设置的顺序排列，起始侧固定列排到最前、末尾侧固定列排到最后。`visible` 的求值上下文是表级而不是行级。
pub(super) fn visible_columns<'a>(
    table: &'a Table,
    ctx: &ClosureCtx<'_>,
) -> Vec<&'a dyn TableColumn> {
    let tab_columns = table
        .toolbar
        .tabs
        .active(table.state.query().tab())
        .and_then(|tab| tab.column_names());
    let mut columns: Vec<&'a dyn TableColumn> = table
        .columns
        .iter()
        .map(|column| &**column)
        .filter(|column: &&dyn TableColumn| {
            let chrome = column.column();
            let in_tab =
                tab_columns.is_none_or(|allowed| allowed.iter().any(|name| name == &chrome.name));
            in_tab && chrome.visible.get(ctx) && toggled_on(table, chrome)
        })
        .collect();
    if let Some(order) = table.state.query().column_order() {
        let rank = |name: &str| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    } else if let Some(tab_order) = tab_columns {
        let rank = |name: &str| {
            tab_order
                .iter()
                .position(|item| item == name)
                .unwrap_or(tab_order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    }
    columns.sort_by_key(|column| {
        let chrome = column.column();
        let pin = match table.state.query().pinned_column(&chrome.name) {
            Some(override_pin) => override_pin,
            None => chrome.fixed,
        };
        match pin {
            Some(ColumnFixed::Start) => 0,
            None => 1,
            Some(ColumnFixed::End) => 2,
        }
    });
    columns
}

fn selection_stats(sink: &mut RenderSink<'_>) {
    sink.render(crate::view! {
        <div class="kxed-selection-stats" aria-live="polite" data-kxed-selection-stats=""></div>
    });
}

pub(super) fn toggled_on(table: &Table, column: &Column) -> bool {
    !column.toggleable
        || table
            .state
            .query()
            .is_column_visible(&column.name, column.toggled_hidden)
}

fn table_element(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let mut attrs = AttrBag::new()
        .class(ElementKind::TABLE.default_classes())
        .data("density", frame.density().as_str());
    if frame.table.view.max_height.is_some() {
        attrs = attrs.data("sticky-head", "");
    }
    if frame.table.view.stack_narrow {
        attrs = attrs.data("stack", "narrow");
    }
    if let Some(width) = frame.table.view.min_width.as_deref().and_then(css_length) {
        attrs = attrs.attr("style", format!("min-width:{width}"));
    }
    let caption_text = frame.table.caption.as_ref().map(|c| c.get(&frame.ctx));
    let caption_ref = caption_text.as_deref();
    let sections = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        head::render(frame, s);
        body::render(frame, s);
        summary::footer(frame, s);
    });
    sink.render(crate::view! {
        <table ..&attrs>
            @if let Some(caption) = caption_ref {
                <caption>{caption}</caption>
            }
            {&sections}
        </table>
    });
}
