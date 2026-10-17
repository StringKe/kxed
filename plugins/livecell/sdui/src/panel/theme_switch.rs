//! 深色模式切换器。配色是一次性 UI 偏好，不进 wire 消息也不进 URL：按钮经 runtime 的 `$theme`
//! 改 `<html>` 上的 `data-kxed-theme` 与 localStorage，服务端渲染结果不受影响。
//! 首帧闪白由 head 里同步加载的 `assets/theme.js` 写回偏好，这里在 Alpine 初始化之后才跑得到。

use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, ThemeMode};
use crate::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, ToHtml};

#[derive(Clone)]
pub struct ThemeSwitch {
    label: Option<Closure<String>>,
    options: Vec<(ThemeMode, Closure<String>)>,
}

impl ThemeSwitch {
    /// 默认三档与 Mantine 的配色切换一致：Light、Dark、Auto，Auto 即跟随系统的 `system` 档位。
    pub fn make() -> Self {
        Self {
            label: None,
            options: vec![
                (ThemeMode::Light, crate::i18n::msg("sdui-theme-light")),
                (ThemeMode::Dark, crate::i18n::msg("sdui-theme-dark")),
                (ThemeMode::System, crate::i18n::msg("sdui-theme-system")),
            ],
        }
    }

    /// 只保留部分档位，或换一套文案。调用它会清空默认三档。
    pub fn options(mut self, options: impl IntoIterator<Item = (ThemeMode, String)>) -> Self {
        self.options = options
            .into_iter()
            .map(|(mode, label)| (mode, Closure::value(label)))
            .collect();
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.options.is_empty() {
            return Html::default();
        }
        let label = self
            .label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-theme"), |label| label.get(ctx));
        HtmlDiv::new()
            .class(ElementKind::THEME_SWITCH.default_classes())
            .class("kxed-segmented")
            .role("radiogroup")
            .aria("label", label)
            .data("kxed-size", "sm")
            .attr("x-data", "{mode: $theme.mode}")
            .children(
                self.options
                    .iter()
                    .map(|(mode, label)| option(*mode, &label.get(ctx))),
            )
            .to_html()
            .style(crate::style!(file: "assets/segmented.css"))
            .style(crate::style!(file: "assets/panel.css"))
    }
}

impl Default for ThemeSwitch {
    fn default() -> Self {
        Self::make()
    }
}

/// 与 SegmentedControl 字段同一套 radio 结构，样式因此只有 segmented.css 一份。radio 不带
/// `data-livecell-model`，不进 field store。`$theme.set` 写回 `<html>` 与本地偏好并返回生效的档位，
/// CSS 用 `:root[data-kxed-theme]` 覆盖 `color-scheme`，因此换档不重排 DOM。
fn option(mode: ThemeMode, label: &str) -> Html {
    let value = mode.value();
    let mut input = HtmlInput::new()
        .class("kxed-sr-only")
        .r#type("radio")
        .name(THEME_GROUP)
        .value(value)
        .attr("x-bind:checked", format!("mode === '{value}'"))
        .attr("x-on:change", format!("mode = $theme.set('{value}')"));
    if mode == ThemeMode::System {
        input = input.checked();
    }
    HtmlLabel::new()
        .class(ElementKind::THEME_SWITCH_OPTION.default_classes())
        .data("kxed-theme-option", value)
        .child(input)
        .child(
            HtmlSpan::new()
                .class("kxed-segmented-item")
                .child(Html::text(label)),
        )
        .to_html()
}

const THEME_GROUP: &str = "kxed-theme-mode";
