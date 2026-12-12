//! 表级预计算的列静态属性与行级静态 HTML 模板，行渲染热循环直接借用。

use super::fixed;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::Column;
use crate::sdui::HtmlBuffer;

/// 每列在表级一次性预计算的 `<td>` 静态属性元数据，行渲染热循环直接借用。
pub(in crate::sdui::table) struct ColumnRenderMeta {
    pub td_open_prefix: String,
    pub static_style_attr: String,
    pub has_dynamic_attrs: bool,
}

impl ColumnRenderMeta {
    pub(super) fn compute(column: &Column, sticky: &fixed::Sticky) -> Self {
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
pub(in crate::sdui::table) struct RowTemplates {
    pub select_unchecked: String,
    pub select_checked: String,
    pub select_mixed: String,
    pub tree_toggle_open: String,
    pub tree_toggle_closed: String,
}

impl RowTemplates {
    pub(super) fn build(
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
