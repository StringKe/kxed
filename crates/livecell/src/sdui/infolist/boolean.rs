//! 布尔 entry：真假各自渲染成一个图标与一个语义色。取值缺席时走空值占位，否则一条还没有数据的记录会显示成一个明确的「假」。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::display::display_style;
use crate::sdui::schema::{Closure, Color, ElementKind, IntoClosure};
use crate::sdui::value::boolean_state;
use crate::sdui::{PreEscaped, RenderSink, push_style};

/// 布尔条目。真假判定与 checkbox 的 `is_truthy` 同源，`"yes"`、`1` 与 `true` 都算真。
pub struct BooleanEntry {
    entry: Entry,
    true_icon: Closure<PreEscaped<String>>,
    false_icon: Closure<PreEscaped<String>>,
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
            false_color: Closure::value(Color::Gray),
            true_label: crate::sdui::i18n::msg("sdui-boolean-true"),
            false_label: crate::sdui::i18n::msg("sdui-boolean-false"),
        }
    }

    closure_builders! {
        true_icon(icon: PreEscaped<String>);
        false_icon(icon: PreEscaped<String>);
        true_color(color: Color);
        false_color(color: Color);
        /// 真值的无障碍文本。图标本身没有文字，屏幕阅读器读到的就是这一句。
        true_label(label: String);
        false_label(label: String);
    }
}

impl InfolistEntry for BooleanEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let Some(value) = prepared.resolved() else {
            prepared.placeholder(sink);
            return;
        };
        let Some(state) = boolean_state(Some(value.as_ref())) else {
            prepared.placeholder(sink);
            return;
        };
        let ctx = prepared.ctx();
        let (icon, color, label) = if state {
            (&self.true_icon, &self.true_color, &self.true_label)
        } else {
            (&self.false_icon, &self.false_color, &self.false_label)
        };
        let text = label.get(ctx);
        let icon_html = icon.get(ctx);
        let class = format!(
            "kxed-badge {} {}",
            ElementKind::INFOLIST_BOOLEAN.default_classes(),
            color.get(ctx).class()
        );
        sink.render(crate::view! {
            <span class={&class} data-variant="light">
                <span aria-hidden="true">{&icon_html}</span>
                <span>{&text}</span>
            </span>
        });
        push_style(sink, display_style());
    }
}

fn check_icon() -> PreEscaped<String> {
    crate::sdui::icons::check()
}

fn cross_icon() -> PreEscaped<String> {
    crate::sdui::icons::x()
}

entry_builders!(BooleanEntry);
