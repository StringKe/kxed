//! 药丸列：取值渲染成 badge，配色按取值映射。映射目标是 `Color` 语义常量而不是任意字符串，因此不需要 CSS 白名单，外观由 `.kxed-color-*` 写出的 `--kxed-role-*` 决定。

use super::TableColumn;
use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use crate::sdui::display::{StateDisplay, display_style, render_empty, state_builders};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};
use std::collections::HashMap;

/// 药丸列。没有命中任何映射时药丸不带语义色 class，转而继承 `<td>` 上通用 `color` builder 写出的角色变量，因此「默认色加少数例外」只需要两行声明。
pub struct BadgeColumn {
    column: Column,
    text: Option<Closure<String>>,
    states: HashMap<String, StateDisplay>,
    icons: HashMap<String, Closure<PreEscaped<String>>>,
}

impl BadgeColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.assets = Assets::default().styles([column_style(), display_style()]);
        Self {
            column,
            text: None,
            states: HashMap::new(),
            icons: HashMap::new(),
        }
    }

    /// 自定义药丸文字。闭包上下文以整条记录为求值根，取值到展示名的映射在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    state_builders!();

    /// 取值文本化后等于 `value` 时在药丸里贴一个图标；重复登记时后者覆盖前者。
    pub fn icon_for(
        mut self,
        value: impl Into<String>,
        icon: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        self.icons.insert(value.into(), icon.into_closure());
        self
    }
}

impl TableColumn for BadgeColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    /// 文字由 `format_state_using` 按整行算出时没有固定对照，导出保留原值。
    fn state_labels(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        if self.text.is_some() {
            return Vec::new();
        }
        self.states
            .iter()
            .filter_map(|(value, state)| Some((value.clone(), state.label.as_ref()?.get(ctx))))
            .collect()
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let state = cell.state();
        let display = self.states.get(&state);
        let raw = match &self.text {
            Some(text) => text.get(cell.ctx()),
            None => match display.and_then(|item| item.label.as_ref()) {
                Some(label) => label.get(cell.ctx()),
                None => state.clone(),
            },
        };
        if cell.render_empty_link(&raw, sink) {
            return;
        }
        let text = cell.decorated_text(&raw);
        // 空值不套药丸：一个空药丸看起来像一处渲染故障。给空值写了文案的按普通文本出，没写的出淡色占位。
        if state.is_empty() {
            if raw.trim().is_empty() {
                render_empty(text.as_str(), sink);
            } else {
                cell.decorated(text, sink);
            }
            return;
        }
        let text_ref = text.as_str();
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let mut attrs = AttrBag::new().class(BADGE).data("variant", "light");
                if let Some(color) = display.and_then(|item| item.color) {
                    attrs = attrs.class(color.class());
                }
                let icon_html = self.icons.get(&state).map(|icon| icon.get(cell.ctx()));
                let icon_ref = icon_html.as_ref();
                let icon_class = ElementKind::TABLE_CELL_ICON.default_classes();
                sink.render(crate::view! {
                    <span ..&attrs>
                        @if let Some(icon) = icon_ref {
                            <span class={icon_class} aria-hidden="true">{icon}</span>
                        }
                        {text_ref}
                    </span>
                });
            }),
            sink,
        );
    }
}

/// 表格里的药丸就是 SDUI Badge 的 light variant 与 md 档，几何只在 Badge 的样式里定义一次。
pub(crate) const BADGE: &str = "kxed-badge";

/// 行内状态没有可用动作时的只读徽章，与可编辑的下拉触发键区分。
pub(super) fn render_readonly_badge(
    cell: &PreparedColumn<'_>,
    state: &str,
    label: &str,
    color: Option<Color>,
    sink: &mut RenderSink<'_>,
) {
    if state.is_empty() {
        cell.decorated(cell.display_text(), sink);
        return;
    }
    crate::sdui::push_style(sink, display_style());
    let mut attrs = AttrBag::new()
        .class("kxed-badge kxed-action-select-badge")
        .data("variant", "light");
    if let Some(color) = color {
        attrs = attrs.class(color.class());
    }
    sink.render(crate::view! { <span ..&attrs>{label}</span> });
}

column_builders!(BadgeColumn);
column_link_builders!(BadgeColumn);
