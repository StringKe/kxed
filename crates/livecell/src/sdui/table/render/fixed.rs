//! 固定列的贴边偏移。偏移在服务端按声明的列宽累加成 `calc()`，浏览器只负责 sticky 与滚动阴影；
//! 选择、展开与拖拽这些前导列在有起始侧固定列时一起贴边，宽度统一取 `--kxed-table-lead`。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::{css_length, Column, ColumnFixed};
use crate::sdui::HtmlAttributes;

pub(super) const FIXED_START: &str = "kxed-table-fixed-start";
pub(super) const FIXED_START_EDGE: &str = "kxed-table-fixed-start-edge";
pub(super) const FIXED_END: &str = "kxed-table-fixed-end";
pub(super) const FIXED_END_EDGE: &str = "kxed-table-fixed-end-edge";
const LEAD: &str = "kxed-table-lead";
const ACTIONS_WIDTH: &str = "--kxed-table-actions-width";

/// 一个单元格的固定列装饰：追加的 class、data-pin 方向与 style 声明。
#[derive(Default)]
pub(in crate::sdui::table) struct Sticky {
    pub classes: Vec<&'static str>,
    pub style: Vec<String>,
    pub pin: Option<ColumnFixed>,
}

impl Sticky {
    /// 追加 class 与 `data-pin`；style 已经由列的 `*_attributes_with` 合并写入。
    pub fn apply(&self, mut attributes: HtmlAttributes) -> HtmlAttributes {
        for class in &self.classes {
            attributes = attributes.class(*class);
        }
        if let Some(pin) = self.pin {
            attributes = attributes.data("pin", pin.as_str());
        }
        attributes
    }

    /// 追加 class、`data-pin` 并写入 style，给没有列 style 的前导、动作与空白单元格用。
    pub fn styled(&self, attributes: HtmlAttributes) -> HtmlAttributes {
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
        match self.state.query().pinned_column(&column.name) {
            Some(override_pin) => override_pin,
            None => column.fixed,
        }
    }

    pub fn has_fixed_start(&self) -> bool {
        self.columns
            .iter()
            .any(|column| self.effective_pin(column.column()) == Some(ColumnFixed::Start))
    }

    pub fn has_sticky_actions(&self) -> bool {
        self.table.rows.actions.is_some()
            && (self.table.view.sticky_actions || self.table.view.fixed_actions.is_some())
    }

    pub fn has_fixed(&self) -> bool {
        self.columns
            .iter()
            .any(|column| self.effective_pin(column.column()).is_some())
            || self.has_sticky_actions()
    }

    /// 第 `index` 个前导列的属性。`kind` 是它的基础槽位 class。前导列右侧总有起始侧固定的数据列，阴影因此只画在数据列上。
    pub fn lead(&self, index: u32, kind: ElementKind) -> HtmlAttributes {
        let attributes = HtmlAttributes::new().class(kind.default_classes());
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
    pub fn sticky(&self, position: usize) -> Sticky {
        let Some(column) = self.columns.get(position) else {
            return Sticky::default();
        };
        match self.effective_pin(column.column()) {
            Some(ColumnFixed::Start) => {
                let mut parts = vec![format!("var(--kxed-table-lead) * {}", self.leading())];
                parts.extend(
                    self.columns[..position]
                        .iter()
                        .filter(|earlier| {
                            self.effective_pin(earlier.column()) == Some(ColumnFixed::Start)
                        })
                        .filter_map(|earlier| width(earlier.column().width.as_deref())),
                );
                let edge = self.columns[position + 1..]
                    .iter()
                    .all(|later| self.effective_pin(later.column()) != Some(ColumnFixed::Start));
                sticky(
                    ColumnFixed::Start,
                    FIXED_START,
                    FIXED_START_EDGE,
                    edge,
                    "inset-inline-start",
                    &parts,
                )
            }
            Some(ColumnFixed::End) => {
                let mut parts = vec!["0px".to_string()];
                if self.table.rows.actions.is_some() {
                    parts.extend(self.actions_offset());
                }
                parts.extend(
                    self.columns[position + 1..]
                        .iter()
                        .filter(|later| {
                            self.effective_pin(later.column()) == Some(ColumnFixed::End)
                        })
                        .filter_map(|later| width(later.column().width.as_deref())),
                );
                let edge = self.columns[..position]
                    .iter()
                    .all(|earlier| self.effective_pin(earlier.column()) != Some(ColumnFixed::End));
                sticky(
                    ColumnFixed::End,
                    FIXED_END,
                    FIXED_END_EDGE,
                    edge,
                    "inset-inline-end",
                    &parts,
                )
            }
            None => Sticky::default(),
        }
    }

    /// 行动作列在 `sticky_actions` 或 `fixed_actions` 下贴在末尾。
    pub fn actions_sticky(&self) -> Sticky {
        if !self.has_sticky_actions() {
            return Sticky::default();
        }
        let edge = self
            .columns
            .iter()
            .all(|column| self.effective_pin(column.column()) != Some(ColumnFixed::End));
        let mut sticky = sticky(
            ColumnFixed::End,
            FIXED_END,
            FIXED_END_EDGE,
            edge,
            "inset-inline-end",
            &["0px".to_string()],
        );
        if let Some(width) = self
            .table
            .view
            .fixed_actions
            .as_deref()
            .and_then(css_length)
        {
            sticky.style.push(format!("width:{width}"));
        }
        sticky
    }

    /// 固定行动作列未声明显式数值宽度（含 `max-content` 或默认 `sticky_actions`）时，末端固定列读 runtime 实测的 `--kxed-table-actions-width`。
    pub fn has_content_sized_actions(&self) -> bool {
        if !self.has_sticky_actions() {
            return false;
        }
        match self.table.view.fixed_actions.as_deref() {
            Some(raw) => css_length(raw).is_some() && width(Some(raw)).is_none(),
            None => true,
        }
    }

    fn actions_offset(&self) -> Option<String> {
        if self.has_content_sized_actions() {
            return Some(format!("var({ACTIONS_WIDTH}, 0px)"));
        }
        width(self.table.view.fixed_actions.as_deref())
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
    }
}

/// 只有数值长度能进偏移的 `calc()`；`auto`、`max-content` 这类关键字写进去整条声明失效。
fn width(raw: Option<&str>) -> Option<String> {
    raw.and_then(css_length)
        .filter(|length| length.starts_with(|first: char| first.is_ascii_digit() || first == '.'))
        .map(str::to_string)
}
