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
                .child(
                    HtmlSpan::new()
                        .class("kxed-segmented-icon")
                        .aria("hidden", "true")
                        .child(Html::dangerously_from_raw(icon(mode))),
                )
                .child(
                    HtmlSpan::new()
                        .class("kxed-theme-switch-text")
                        .child(Html::text(label)),
                ),
        )
        .to_html()
}

/// 窄屏顶栏只显示图标（panel.css），文字仍是选项的可访问名。图标与文字同高，颜色跟随选项文字色。
fn icon(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => SUN,
        ThemeMode::Dark => MOON,
        ThemeMode::System => DESKTOP,
    }
}

const SUN: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"4\"/><path d=\"M3 12h1m8 -9v1m8 8h1m-9 8v1m-6.4 -15.4l.7 .7m12.1 -.7l-.7 .7m0 11.4l.7 .7m-12.1 -.7l-.7 .7\"/></svg>";
const MOON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M12 3c.132 0 .263 0 .393 0a7.5 7.5 0 0 0 7.92 12.446a9 9 0 1 1 -8.313 -12.454z\"/></svg>";
const DESKTOP: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M3 5a1 1 0 0 1 1 -1h16a1 1 0 0 1 1 1v10a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1z\"/><path d=\"M7 20h10\"/><path d=\"M9 16v4\"/><path d=\"M15 16v4\"/></svg>";

const THEME_GROUP: &str = "kxed-theme-mode";
