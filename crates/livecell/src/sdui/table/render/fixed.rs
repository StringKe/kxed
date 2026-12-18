//! 固定列的贴边偏移。偏移在服务端按声明的列宽累加成 `calc()`，浏览器只负责 sticky 与滚动阴影；
//! 选择、展开与拖拽这些前导列在有起始侧固定列时一起贴边，宽度统一取 `--kxed-table-lead`。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::{css_length, Column, ColumnFixed, TableColumn};
use crate::sdui::table::component::Table;
use crate::sdui::table::state::TableState;
use crate::sdui::{AttrBag, AttrBagExt};

pub(super) const FIXED_START: &str = "kxed-table-fixed-start";
pub(super) const FIXED_START_EDGE: &str = "kxed-table-fixed-start-edge";
pub(super) const FIXED_END: &str = "kxed-table-fixed-end";
pub(super) const FIXED_END_EDGE: &str = "kxed-table-fixed-end-edge";
const LEAD: &str = "kxed-table-lead";
const ACTIONS_WIDTH: &str = "--kxed-table-actions-width";

/// 一个单元格的固定列装饰：追加的 class、data-pin 方向与 style 声明。
#[derive(Clone, Default)]
pub(in crate::sdui::table) struct Sticky {
    pub classes: Vec<&'static str>,
    pub style: Vec<String>,
    pub pin: Option<ColumnFixed>,
    /// 偏移引用 runtime 实测的 `--kxed-table-actions-width`，写成 `data-kxed-actions-width` 供浏览器端判断要不要测量。
    pub reads_actions_width: bool,
    /// 单元格声明了显式数值宽度，写成 `data-width`；没有它的操作列由 `table-view.css` 收窄到 1%。
    pub has_width: bool,
}

static EMPTY_STICKY: Sticky = Sticky {
    classes: Vec::new(),
    style: Vec::new(),
    pin: None,
    reads_actions_width: false,
    has_width: false,
};

/// 每行共享的固定操作文案，构造 `Frame` 时按需解析一次，避免逐行重复 Fluent 查找。
pub(super) struct RowLabels {
    pub select_row: String,
    pub expand: String,
    pub collapse: String,
    pub move_up: String,
    pub move_down: String,
}

impl RowLabels {
    pub(super) fn compute(
        table: &Table,
        ctx: &crate::sdui::schema::ClosureCtx<'_>,
        tree: bool,
        reorderable: bool,
    ) -> Self {
        let expandable = table.view.expand.is_some();
        Self {
            select_row: if table.rows.selectable {
                table.rows.select_row_label.get(ctx)
            } else {
                String::new()
            },
            expand: if expandable || tree {
                table.view.expand_label.get(ctx)
            } else {
                String::new()
            },
            collapse: if expandable || tree {
                table.view.collapse_label.get(ctx)
            } else {
                String::new()
            },
            move_up: if reorderable {
                table.rows.move_up_label.get(ctx)
            } else {
                String::new()
            },
            move_down: if reorderable {
                table.rows.move_down_label.get(ctx)
            } else {
                String::new()
            },
        }
    }
}

/// 整表渲染期一次性预计算的固定列元数据，每行/每格只借用。
pub(super) struct FixedLayout {
    pub sticky_cols: Vec<Sticky>,
    pub actions_sticky: Sticky,
    pub has_fixed_start: bool,
    pub has_fixed: bool,
}

impl FixedLayout {
    pub(super) fn compute(
        table: &Table,
        state: &TableState,
        columns: &[&dyn TableColumn],
        leading: u32,
    ) -> Self {
        let pins: Vec<Option<ColumnFixed>> = columns
            .iter()
            .map(|col| effective_pin(state, col.column()))
            .collect();
        let has_fixed_start = pins.contains(&Some(ColumnFixed::Start));
        let has_sticky_actions = table.rows.actions.is_some()
            && (table.view.sticky_actions || table.view.fixed_actions.is_some());
        let has_fixed = pins.iter().any(Option::is_some) || has_sticky_actions;
        let last_start = pins
            .iter()
            .rposition(|pin| *pin == Some(ColumnFixed::Start));
        let first_end = pins.iter().position(|pin| *pin == Some(ColumnFixed::End));
        let act_offset = actions_offset(table, has_sticky_actions);

        let end_widths: Vec<(usize, String)> = pins
            .iter()
            .enumerate()
            .filter(|(_, pin)| **pin == Some(ColumnFixed::End))
            .filter_map(|(pos, _)| width(columns[pos].column().width.as_deref()).map(|w| (pos, w)))
            .collect();

        let mut start_parts = vec![format!("var(--kxed-table-lead) * {leading}")];
        let mut sticky_cols = Vec::with_capacity(columns.len());
        for (position, pin) in pins.iter().enumerate() {
            let entry = match pin {
                Some(ColumnFixed::Start) => {
                    let s = sticky(
                        ColumnFixed::Start,
                        FIXED_START,
                        FIXED_START_EDGE,
                        last_start == Some(position),
                        "inset-inline-start",
                        &start_parts,
                    );
                    if let Some(w) = width(columns[position].column().width.as_deref()) {
                        start_parts.push(w);
                    }
                    s
                }
                Some(ColumnFixed::End) => {
                    let mut parts = vec!["0px".to_string()];
                    if table.rows.actions.is_some() {
                        parts.extend(act_offset.iter().cloned());
                    }
                    parts.extend(
                        end_widths
                            .iter()
                            .filter(|(idx, _)| *idx > position)
                            .map(|(_, w)| w.clone()),
                    );
                    sticky(
                        ColumnFixed::End,
                        FIXED_END,
                        FIXED_END_EDGE,
                        first_end == Some(position),
                        "inset-inline-end",
                        &parts,
                    )
                }
                None => Sticky::default(),
            };
            sticky_cols.push(entry);
        }

        let actions_sticky = if !has_sticky_actions {
            Sticky::default()
        } else {
            let mut s = sticky(
                ColumnFixed::End,
                FIXED_END,
                FIXED_END_EDGE,
                first_end.is_none(),
                "inset-inline-end",
                &["0px".to_string()],
            );
            // 只写数值宽度。`max-content` 这类关键字写到单元格上，表格自动布局按 auto 处理，照样把多出的宽度分给操作列；
            // 按内容定宽交给 `table-view.css` 的 1% 规则收紧。
            if let Some(w) = width(table.view.fixed_actions.as_deref()) {
                s.style.push(format!("width:{w}"));
                s.has_width = true;
            }
            s
        };

        Self {
            sticky_cols,
            actions_sticky,
            has_fixed_start,
            has_fixed,
        }
    }
}

fn effective_pin(state: &TableState, column: &Column) -> Option<ColumnFixed> {
    match state.query().pinned_column(&column.name) {
        Some(override_pin) => override_pin,
        None => column.fixed,
    }
}

fn has_content_sized_actions(table: &Table, has_sticky_actions: bool) -> bool {
    if !has_sticky_actions {
        return false;
    }
    match table.view.fixed_actions.as_deref() {
        Some(raw) => css_length(raw).is_some() && width(Some(raw)).is_none(),
        None => true,
    }
}

fn actions_offset(table: &Table, has_sticky_actions: bool) -> Option<String> {
    if has_content_sized_actions(table, has_sticky_actions) {
        return Some(format!("var({ACTIONS_WIDTH}, 0px)"));
    }
    width(table.view.fixed_actions.as_deref())
}

impl Sticky {
    /// 追加 class 与 `data-pin`；style 已经由列的 `*_attributes_with` 合并写入。
    pub fn apply(&self, mut attributes: AttrBag) -> AttrBag {
        for class in &self.classes {
            attributes = attributes.class(*class);
        }
        if let Some(pin) = self.pin {
            attributes = attributes.data("pin", pin.as_str());
        }
        if self.reads_actions_width {
            attributes = attributes.data("kxed-actions-width", "");
        }
        if self.has_width {
            attributes = attributes.data("width", "");
        }
        attributes
    }

    /// 追加 class、`data-pin` 并写入 style，给没有列 style 的前导、动作与空白单元格用。
    pub fn styled(&self, attributes: AttrBag) -> AttrBag {
        let attributes = self.apply(attributes);
        if self.style.is_empty() {
            attributes
        } else {
            attributes.attr("style", self.style.join(";"))
        }
    }
}

impl Frame<'_> {
    /// 某一列生效的固定侧：运行时覆盖优先于列声明。
    pub fn effective_pin(&self, column: &Column) -> Option<ColumnFixed> {
        effective_pin(self.state, column)
    }

    pub fn has_fixed_start(&self) -> bool {
        self.fixed.has_fixed_start
    }

    pub fn has_sticky_actions(&self) -> bool {
        self.table.rows.actions.is_some()
            && (self.table.view.sticky_actions || self.table.view.fixed_actions.is_some())
    }

    pub fn has_fixed(&self) -> bool {
        self.fixed.has_fixed
    }

    /// 第 `index` 个前导列的属性。`kind` 是它的基础槽位 class。前导列右侧总有起始侧固定的数据列，阴影因此只画在数据列上。
    pub fn lead(&self, index: u32, kind: ElementKind) -> AttrBag {
        let attributes = AttrBag::new().class(kind.default_classes());
        if !self.has_fixed_start() {
            return attributes;
        }
        attributes
            .class(LEAD)
            .class(FIXED_START)
            .data("pin", ColumnFixed::Start.as_str())
            .attr(
                "style",
                format!(
                    "inset-inline-start:var(--kxed-pin-offset, calc(var(--kxed-table-lead) * {index}))"
                ),
            )
    }

    /// 第 `position` 个数据列（按本次渲染的列顺序）的固定列装饰。
    pub fn sticky(&self, position: usize) -> &Sticky {
        self.fixed
            .sticky_cols
            .get(position)
            .unwrap_or(&EMPTY_STICKY)
    }

    /// 行动作列在 `sticky_actions` 或 `fixed_actions` 下贴在末尾。
    pub fn actions_sticky(&self) -> &Sticky {
        &self.fixed.actions_sticky
    }

    /// 固定行动作列未声明显式数值宽度（含 `max-content` 或默认 `sticky_actions`）时，末端固定列读 runtime 实测的 `--kxed-table-actions-width`。
    pub fn has_content_sized_actions(&self) -> bool {
        has_content_sized_actions(self.table, self.has_sticky_actions())
    }
}

fn sticky(
    pin: ColumnFixed,
    class: &'static str,
    edge_class: &'static str,
    edge: bool,
    side: &str,
    parts: &[String],
) -> Sticky {
    let mut classes = vec![class];
    if edge {
        classes.push(edge_class);
    }
    Sticky {
        classes,
        style: vec![format!(
            "{side}:var(--kxed-pin-offset, calc({}))",
            parts.join(" + ")
        )],
        pin: Some(pin),
        reads_actions_width: parts.iter().any(|part| part.contains(ACTIONS_WIDTH)),
        has_width: false,
    }
}

/// 只有数值长度能进偏移的 `calc()`；`auto`、`max-content` 这类关键字写进去整条声明失效。
fn width(raw: Option<&str>) -> Option<String> {
    raw.and_then(css_length)
        .filter(|length| length.starts_with(|first: char| first.is_ascii_digit() || first == '.'))
        .map(str::to_string)
}
