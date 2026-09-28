//! 深色模式切换器。配色是一次性 UI 偏好，不进 wire 消息也不进 URL：
//! 按钮只改 `<html>` 上的 `data-kxed-theme` 与 localStorage，服务端渲染结果不受影响。
//! 首帧闪白要靠 document layout 在 head 里同步写回偏好，这里在 Alpine 初始化之后才跑得到。

use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, ThemeMode};
use crate::{Html, HtmlButton, HtmlDiv, ToHtml};

#[derive(Clone)]
pub struct ThemeSwitch {
    label: Option<Closure<String>>,
    options: Vec<(ThemeMode, Closure<String>)>,
}

impl ThemeSwitch {
    /// 默认三档与 Mantine 的配色切换一致：Light、Dark、Auto，Auto 即跟随系统的 `system` 档位。
    pub fn new() -> Self {
        Self {
            label: None,
            options: vec![
                (ThemeMode::Light, Closure::value("Light".to_string())),
                (ThemeMode::Dark, Closure::value("Dark".to_string())),
                (ThemeMode::System, Closure::value("Auto".to_string())),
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
            .map_or_else(|| "Theme".to_string(), |label| label.get(ctx));
        HtmlDiv::new()
            .class(ElementKind::THEME_SWITCH.default_classes())
            .role("group")
            .aria("label", label)
            .attr("x-data", initial_state())
            .attr("x-init", apply_expression("mode"))
            .children(
                self.options
                    .iter()
                    .map(|(mode, label)| option(*mode, &label.get(ctx))),
            )
            .to_html()
            .style(crate::style!(file: "assets/panel.css"))
    }
}

impl Default for ThemeSwitch {
    fn default() -> Self {
        Self::new()
    }
}

/// 读回存下的偏好，读不到时退回 `System`。
fn initial_state() -> String {
    format!(
        "{{mode: localStorage.getItem('{key}') || '{default}'}}",
        key = ThemeMode::STORAGE_KEY,
        default = ThemeMode::System.value()
    )
}

/// 把当前档位写回 `<html>`。CSS 用 `:root[data-kxed-theme]` 覆盖 `color-scheme`，
/// 因此换档不重排 DOM。
fn apply_expression(source: &str) -> String {
    format!(
        "document.documentElement.setAttribute('{attribute}', {source})",
        attribute = ThemeMode::ATTRIBUTE
    )
}

fn option(mode: ThemeMode, label: &str) -> Html {
    let value = mode.value();
    let click = format!(
        "mode='{value}'; localStorage.setItem('{key}', '{value}'); {apply}",
        key = ThemeMode::STORAGE_KEY,
        apply = apply_expression(&format!("'{value}'"))
    );
    HtmlButton::new()
        .class(ElementKind::THEME_SWITCH_OPTION.default_classes())
        .r#type("button")
        .data("kxed-theme-option", value)
        .aria("pressed", (mode == ThemeMode::System).to_string())
        .attr("x-bind:aria-pressed", format!("mode === '{value}'"))
        .attr("x-on:click", click)
        .child(Html::text(label))
        .to_html()
}
