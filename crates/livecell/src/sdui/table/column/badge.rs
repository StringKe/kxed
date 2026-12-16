//! 药丸列：取值渲染成 badge，配色按取值映射。映射目标是 `Color` 语义常量而不是任意字符串，因此不需要 CSS 白名单，外观由 `.kxed-color-*` 写出的 `--kxed-role-*` 决定。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::display::display_style;
use crate::sdui::schema::{Closure, Color, ElementKind, IntoClosure};
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};

/// 药丸列。没有命中任何映射时药丸不带语义色 class，转而继承 `<td>` 上通用 `color` builder 写出的角色变量，因此「默认色加少数例外」只需要两行声明。
pub struct BadgeColumn {
    column: Column,
    text: Option<Closure<String>>,
    labels: Vec<(String, Closure<String>)>,
    colors: Vec<(String, Color)>,
    icons: Vec<(String, Closure<PreEscaped<String>>)>,
}

impl BadgeColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.assets = Assets::default().styles([column_style(), display_style()]);
        Self {
            column,
            text: None,
            labels: Vec::new(),
            colors: Vec::new(),
            icons: Vec::new(),
        }
    }

    /// 自定义药丸文字。闭包上下文以整条记录为求值根，取值到展示名的映射在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// 取值文本化后等于 `value` 时显示指定文案，免去手写 `format_state_using` 样板。
    pub fn label_for(mut self, value: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        let value = value.into();
        self.labels.retain(|(known, _)| known != &value);
        self.labels.push((value, label.into_closure()));
        self
    }

    /// 批量登记枚举值到展示文案的映射。
    pub fn labels<S, L>(mut self, labels: impl IntoIterator<Item = (S, L)>) -> Self
    where
        S: Into<String>,
        L: IntoClosure<String>,
    {
        for (value, label) in labels {
            self = self.label_for(value, label);
        }
        self
    }

    /// 取值文本化后等于 `value` 时用这个语义色；重复登记时后者覆盖前者。
    pub fn color_for(mut self, value: impl Into<String>, color: Color) -> Self {
        let value = value.into();
        self.colors.retain(|(known, _)| known != &value);
        self.colors.push((value, color));
        self
    }

    /// 批量登记取值到语义色的映射。
    pub fn colors<S>(mut self, colors: impl IntoIterator<Item = (S, Color)>) -> Self
    where
        S: Into<String>,
    {
        for (value, color) in colors {
            self = self.color_for(value, color);
        }
        self
    }

    /// 一站式登记状态值对应的展示文案与语义色。
    pub fn state(
        self,
        value: impl Into<String>,
        label: impl IntoClosure<String>,
        color: Color,
    ) -> Self {
        let value = value.into();
        self.label_for(value.clone(), label).color_for(value, color)
    }

    /// 批量登记状态值对应的展示文案与语义色。
    pub fn states<S, L>(mut self, states: impl IntoIterator<Item = (S, L, Color)>) -> Self
    where
        S: Into<String>,
        L: IntoClosure<String>,
    {
        for (value, label, color) in states {
            self = self.state(value, label, color);
        }
        self
    }

    /// 取值文本化后等于 `value` 时在药丸里贴一个图标；重复登记时后者覆盖前者。
    pub fn icon_for(
        mut self,
        value: impl Into<String>,
        icon: impl IntoClosure<PreEscaped<String>>,
    ) -> Self {
        let value = value.into();
        self.icons.retain(|(known, _)| known != &value);
        self.icons.push((value, icon.into_closure()));
        self
    }
}

impl TableColumn for BadgeColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let state = cell.state();
        let text = match &self.text {
            Some(text) => cell.decorated_text(&text.get(cell.ctx())),
            None => match self.labels.iter().find(|(value, _)| value == &state) {
                Some((_, label)) => cell.decorated_text(&label.get(cell.ctx())),
                None => cell.display_text(),
            },
        };
        // 空值不套药丸：一个空药丸看起来像一处渲染故障，占位文本按普通文本出。
        if state.is_empty() {
            cell.decorated(text, sink);
            return;
        }
        let text_ref = text.as_str();
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let mut attrs = AttrBag::new().class(BADGE).data("variant", "light");
                if let Some((_, color)) = self.colors.iter().find(|(value, _)| value == &state) {
                    attrs = attrs.class(color.class());
                }
                let icon_html = self
                    .icons
                    .iter()
                    .find(|(value, _)| value == &state)
                    .map(|(_, icon)| icon.get(cell.ctx()));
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
