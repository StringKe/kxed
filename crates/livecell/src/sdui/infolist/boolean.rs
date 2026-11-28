//! 布尔 entry：真假各自渲染成一个图标与一个语义色。取值缺席时走空值占位，否则一条还没有数据的记录会显示成一个明确的「假」。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, Color, ElementKind, IntoClosure};
use crate::sdui::value::is_truthy;
use crate::sdui::{Html, HtmlElement, HtmlSpan, ToHtml};

/// 布尔条目。真假判定与 checkbox 的 `is_truthy` 同源，`"yes"`、`1` 与 `true` 都算真。
pub struct BooleanEntry {
    entry: Entry,
    true_icon: Closure<Html>,
    false_icon: Closure<Html>,
    true_color: Closure<Color>,
    false_color: Closure<Color>,
    true_label: Closure<String>,
    false_label: Closure<String>,
}

impl BooleanEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            true_icon: Closure::value(check_icon()),
            false_icon: Closure::value(cross_icon()),
            true_color: Closure::value(Color::Success),
            false_color: Closure::value(Color::Danger),
            true_label: crate::sdui::i18n::msg("sdui-boolean-true"),
            false_label: crate::sdui::i18n::msg("sdui-boolean-false"),
        }
    }

    pub fn true_icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.true_icon = icon.into_closure();
        self
    }

    pub fn false_icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.false_icon = icon.into_closure();
        self
    }

    pub fn true_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.true_color = color.into_closure();
        self
    }

    pub fn false_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.false_color = color.into_closure();
        self
    }

    /// 真值的无障碍文本。图标本身没有文字，屏幕阅读器读到的就是这一句。
    pub fn true_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.true_label = label.into_closure();
        self
    }

    pub fn false_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.false_label = label.into_closure();
        self
    }
}

impl InfolistEntry for BooleanEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let Some(value) = prepared.resolved() else {
            return prepared.placeholder();
        };
        let ctx = prepared.ctx();
        let state = is_truthy(Some(value.as_ref()));
        let (icon, color, label) = if state {
            (&self.true_icon, &self.true_color, &self.true_label)
        } else {
            (&self.false_icon, &self.false_color, &self.false_label)
        };
        HtmlSpan::new()
            .class(ElementKind::INFOLIST_BOOLEAN.default_classes())
            .class(color.get(ctx).class())
            .role("img")
            .aria("label", label.get(ctx))
            .child(icon.get(ctx))
            .to_html()
    }
}

/// 内置图标用 inline SVG 而不是字符或图标字体：schema 层不带图标集，也不能假设页面装了哪套字体，SVG 则跟随当前 `color` 与字号。
fn check_icon() -> Html {
    stroke_icon("M3.5 8.5 6.5 11.5 12.5 4.5")
}

fn cross_icon() -> Html {
    stroke_icon("M4 4 12 12M12 4 4 12")
}

fn stroke_icon(path: &str) -> Html {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 16 16")
        .attr("width", "1em")
        .attr("height", "1em")
        .attr("fill", "none")
        .attr("stroke", "currentColor")
        .attr("stroke-width", "2")
        .attr("stroke-linecap", "round")
        .attr("stroke-linejoin", "round")
        .aria("hidden", "true")
        .child(HtmlElement::new("path").attr("d", path))
        .to_html()
}

entry_builders!(BooleanEntry);
