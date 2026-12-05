//! 布尔列：自动识别布尔/0-1/常见开关文本并渲染为语义轻量徽章或简洁 SVG 图标，空值输出柔和 `—`。

use super::badge::BADGE;
use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::i18n::Locale;
use crate::sdui::display::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::{Assets, Html, HtmlSpan, ToHtml};
use serde_json::Value;

const EMPTY_DASH: &str = "—";
const CHECK_SVG: &str = "<svg viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M3.5 8.5 6.5 11.5 12.5 4.5\"/></svg>";
const CROSS_SVG: &str = "<svg viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M4.5 4.5 11.5 11.5M11.5 4.5 4.5 11.5\"/></svg>";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BooleanPreset {
    #[default]
    YesNo,
    Enabled,
    OnOff,
}

impl BooleanPreset {
    const fn label(self, flag: bool, zh: bool) -> &'static str {
        match (self, zh, flag) {
            (Self::YesNo, true, true) => "是",
            (Self::YesNo, true, false) => "否",
            (Self::YesNo, false, true) => "Yes",
            (Self::YesNo, false, false) => "No",
            (Self::Enabled, true, true) => "已启用",
            (Self::Enabled, true, false) => "已停用",
            (Self::Enabled, false, true) => "Enabled",
            (Self::Enabled, false, false) => "Disabled",
            (Self::OnOff, true, true) => "开启",
            (Self::OnOff, true, false) => "关闭",
            (Self::OnOff, false, true) => "On",
            (Self::OnOff, false, false) => "Off",
        }
    }
}

/// 一等公民布尔列：默认渲染语义轻量徽章（`true` 绿、`false` 灰），支持中英文标签预设与图标模式。
pub struct BooleanColumn {
    column: Column,
    preset: BooleanPreset,
    true_label: Option<Closure<String>>,
    false_label: Option<Closure<String>>,
    true_color: Color,
    false_color: Color,
    as_icon: bool,
}

impl BooleanColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.assets = Assets::default().styles([column_style(), display_style()]);
        Self {
            column,
            preset: BooleanPreset::YesNo,
            true_label: None,
            false_label: None,
            true_color: Color::Success,
            false_color: Color::Gray,
            as_icon: false,
        }
    }

    /// 是/否 | Yes/No（默认）。
    pub fn yes_no(mut self) -> Self {
        self.preset = BooleanPreset::YesNo;
        self
    }

    /// 已启用/已停用 | Enabled/Disabled。
    pub fn enabled(mut self) -> Self {
        self.preset = BooleanPreset::Enabled;
        self
    }

    /// 开启/关闭 | On/Off。
    pub fn on_off(mut self) -> Self {
        self.preset = BooleanPreset::OnOff;
        self
    }

    /// 自定义 `true` 文案，优先于内置中英文预设。
    pub fn true_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.true_label = Some(label.into_closure());
        self
    }

    /// 自定义 `false` 文案，优先于内置中英文预设。
    pub fn false_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.false_label = Some(label.into_closure());
        self
    }

    /// 切换为内置简洁 SVG 图标模式（绿勾 / 灰叉），仍通过 `aria-label` 与 `title` 保留语义文案。
    #[allow(clippy::wrong_self_convention)]
    pub fn as_icon(mut self) -> Self {
        self.as_icon = true;
        self
    }

    /// 自定义 `true` 的语义色（默认 `Color::Success`）。
    pub fn true_color(mut self, color: Color) -> Self {
        self.true_color = color;
        self
    }

    /// 自定义 `false` 的语义色（默认 `Color::Gray`）。
    pub fn false_color(mut self, color: Color) -> Self {
        self.false_color = color;
        self
    }

    fn resolve_label(&self, flag: bool, ctx: &ClosureCtx<'_>) -> String {
        let custom = if flag {
            &self.true_label
        } else {
            &self.false_label
        };
        if let Some(label) = custom {
            return label.get(ctx);
        }
        self.preset
            .label(flag, is_zh_locale(ctx.locale()))
            .to_owned()
    }
}

impl TableColumn for BooleanColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let value = cell.value();
        if is_empty_value(value) {
            return cell.decorated(render_empty_cell());
        }
        let Some(flag) = parse_bool(value) else {
            return cell.decorated(Html::text(&cell.display_text()));
        };
        let color = if flag {
            self.true_color
        } else {
            self.false_color
        };
        let label = self.resolve_label(flag, cell.ctx());
        let body = if self.as_icon {
            render_bool_icon(flag, color, &label)
        } else {
            render_colored_badge(color, &label)
        };
        cell.decorated(body)
    }
}

pub(crate) fn is_zh_locale(locale: &Locale) -> bool {
    let tag = locale.as_str();
    tag.len() >= 2 && tag[..2].eq_ignore_ascii_case("zh")
}

/// 识别 `Value::Bool`、数字 `1`/`0` 与常见布尔文本（忽略大小写与前后空白）。
pub(crate) fn parse_bool(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(flag) => Some(*flag),
        Value::Number(num) => {
            if num.as_i64() == Some(1) || num.as_u64() == Some(1) || num.as_f64() == Some(1.0) {
                Some(true)
            } else if num.as_i64() == Some(0)
                || num.as_u64() == Some(0)
                || num.as_f64() == Some(0.0)
            {
                Some(false)
            } else {
                None
            }
        }
        Value::String(raw) => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" => Some(true),
            "false" | "off" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn is_empty_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// 渲染默认语义布尔徽章（`true` 绿 / `false` 灰，按 locale 显示「是/否」或「Yes/No」）。
pub(crate) fn render_bool_badge(flag: bool, locale: &Locale) -> Html {
    let color = if flag { Color::Success } else { Color::Gray };
    let label = BooleanPreset::YesNo.label(flag, is_zh_locale(locale));
    render_colored_badge(color, label)
}

/// 渲染柔和空值占位符 `—`。
pub(crate) fn render_empty_cell() -> Html {
    HtmlSpan::new()
        .class("kxed-cell-empty")
        .child(Html::text(EMPTY_DASH))
        .to_html()
        .style(display_style())
}

fn render_colored_badge(color: Color, label: &str) -> Html {
    HtmlSpan::new()
        .class(BADGE)
        .class(color.class())
        .data("variant", "light")
        .child(Html::text(label))
        .to_html()
        .style(display_style())
}

fn render_bool_icon(flag: bool, color: Color, label: &str) -> Html {
    let svg = if flag { CHECK_SVG } else { CROSS_SVG };
    HtmlSpan::new()
        .class(color.class())
        .attr("style", format!("color:{}", color.text_var()))
        .role("img")
        .aria("label", label)
        .attr("title", label)
        .child(Html::dangerously_from_raw(svg))
        .to_html()
        .style(display_style())
}

column_builders!(BooleanColumn);
column_link_builders!(BooleanColumn);
