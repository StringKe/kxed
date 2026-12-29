//! 布尔列：自动识别布尔/0-1/常见开关文本并渲染为语义轻量徽章或简洁 SVG 图标，空值输出柔和 `-`。

use super::TableColumn;
use super::badge::BADGE;
use super::builders::{column_builders, column_link_builders};
use super::cell_text;
use super::chrome::Column;
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use crate::i18n::Locale;
use crate::sdui::display::{display_style, empty_text, render_empty};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, RenderSink, push_style};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BooleanPreset {
    #[default]
    YesNo,
    Enabled,
    OnOff,
}

impl BooleanPreset {
    const fn i18n_key(self, flag: bool) -> &'static str {
        match (self, flag) {
            (Self::YesNo, true) => "sdui-yes",
            (Self::YesNo, false) => "sdui-no",
            (Self::Enabled, true) => "sdui-boolean-enabled",
            (Self::Enabled, false) => "sdui-boolean-disabled",
            (Self::OnOff, true) => "sdui-boolean-on",
            (Self::OnOff, false) => "sdui-boolean-off",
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
        ctx.sdui(self.preset.i18n_key(flag))
    }
}

impl TableColumn for BooleanColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn state_labels(&self, ctx: &ClosureCtx<'_>) -> Vec<(String, String)> {
        [true, false]
            .map(|flag| (flag.to_string(), self.resolve_label(flag, ctx)))
            .into()
    }

    fn state_key(&self) -> fn(Option<&Value>) -> String {
        |value| parse_bool(value).map_or_else(|| cell_text(value), |flag| flag.to_string())
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let value = cell.value();
        if is_empty_value(value) {
            if cell.render_empty_link("", sink) {
                return;
            }
            cell.decorated(
                Lazy(|sink: &mut RenderSink<'_>| render_empty_cell(sink)),
                sink,
            );
            return;
        }
        let Some(flag) = parse_bool(value) else {
            cell.decorated(cell.display_text(), sink);
            return;
        };
        let color = if flag {
            self.true_color
        } else {
            self.false_color
        };
        let label = self.resolve_label(flag, cell.ctx());
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                if self.as_icon {
                    render_bool_icon(flag, color, &label, sink);
                } else {
                    render_colored_badge(color, &label, sink);
                }
            }),
            sink,
        );
    }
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
            "true" | "1" | "on" | "yes" => Some(true),
            "false" | "0" | "off" | "no" => Some(false),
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

/// 渲染默认语义布尔徽章（`true` 绿 / `false` 灰，按 locale 显示对应本地化文案）。
pub(crate) fn render_bool_badge(flag: bool, locale: &Locale, sink: &mut RenderSink<'_>) {
    let color = if flag { Color::Success } else { Color::Gray };
    let page = crate::sdui::i18n::Language::from(locale.clone());
    let label = crate::sdui::i18n::builtin().text(&page, BooleanPreset::YesNo.i18n_key(flag));
    render_colored_badge(color, &label, sink);
}

pub(crate) fn render_empty_cell(sink: &mut RenderSink<'_>) {
    render_empty(empty_text(), sink);
}

fn render_colored_badge(color: Color, label: &str, sink: &mut RenderSink<'_>) {
    push_style(sink, display_style());
    let attrs = AttrBag::new()
        .class(BADGE)
        .class(color.class())
        .data("variant", "light");
    sink.render(crate::view! {
        <span ..&attrs>{label}</span>
    });
}

fn render_bool_icon(flag: bool, color: Color, label: &str, sink: &mut RenderSink<'_>) {
    push_style(sink, display_style());
    let icon = if flag {
        crate::sdui::icons::check()
    } else {
        crate::sdui::icons::x()
    };
    let attrs = AttrBag::new()
        .class(color.class())
        .attr("style", format!("color:{}", color.text_var()))
        .role("img")
        .aria("label", label)
        .attr("title", label);
    sink.render(crate::view! {
        <span ..&attrs>{&icon}</span>
    });
}

column_builders!(BooleanColumn);
column_link_builders!(BooleanColumn);
