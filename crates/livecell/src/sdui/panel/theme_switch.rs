//! 配色切换器：顶栏上一个图标按钮，点开是浅色、深色、跟随系统三项的小菜单。
//! 配色是一次性 UI 偏好，不进 wire 消息也不进 URL：菜单项经 runtime 的 `$theme` 改 `<html>` 上的 `data-kxed-theme` 与 localStorage。
//! 首帧闪白由 head 里同步加载的 `assets/theme.js` 写回偏好，这里在 Alpine 初始化之后才跑得到。

use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, ThemeMode};
use crate::sdui::{push_style, AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr};

#[derive(Clone)]
pub struct ThemeSwitch {
    label: Option<Closure<String>>,
    options: Vec<(ThemeMode, Closure<String>)>,
}

impl ThemeSwitch {
    /// 默认三档：Light、Dark、Auto，Auto 即跟随系统的 `system` 档位。
    pub fn make() -> Self {
        Self {
            label: None,
            options: vec![
                (ThemeMode::Light, crate::sdui::i18n::msg("sdui-theme-light")),
                (ThemeMode::Dark, crate::sdui::i18n::msg("sdui-theme-dark")),
                (
                    ThemeMode::System,
                    crate::sdui::i18n::msg("sdui-theme-system"),
                ),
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

    /// 外层持有当前档位 `mode`，内层是 Menu 同一份开合状态；Alpine 的嵌套作用域让菜单项读写外层的 `mode`。
    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.options.is_empty() {
            return;
        }
        let label = self
            .label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-theme"), |label| label.get(ctx));
        let ids = DropdownIds::new(ElementKind::THEME_SWITCH.default_classes(), "theme");
        let names = self.current_names(ctx, &label);

        let trigger_attrs = dropdown::trigger(
            AttrBag::new()
                .class(ElementKind::THEME_SWITCH_TRIGGER.default_classes())
                .aria("label", &names.initial)
                .title(&names.initial)
                .attr("x-bind:aria-label", &names.expression)
                .attr("x-bind:title", &names.expression),
            &ids,
        );
        let panel_attrs = dropdown::panel(
            AttrBag::new()
                .class("kxed-menu-panel")
                .class(ElementKind::THEME_SWITCH_PANEL.default_classes())
                .data("placement", "bottom-end"),
            &ids,
        );
        let menu_attrs = dropdown::root(AttrBag::new().class("kxed-menu"))
            .data("livecell-key", "theme-switch");

        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::THEME_SWITCH.default_classes());
        sink.buf
            .push_static("\" x-data=\"{mode: $theme.mode}\"><div");
        menu_attrs.write_to(sink.buf);
        sink.buf.push_static("><button");
        trigger_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        for (mode, _) in &self.options {
            render_trigger_icon(*mode, sink);
        }
        sink.buf.push_static("</button><div");
        panel_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        for (mode, text) in &self.options {
            render_option(*mode, &text.get(ctx), sink);
        }
        sink.buf.push_static("</div></div></div>");

        push_style(sink, crate::sdui::menu::menu_style());
        push_style(
            sink,
            crate::sdui::style!(file: "assets/panel-theme-switch.css"),
        );
    }
}

struct CurrentNames {
    initial: String,
    expression: String,
}

impl ThemeSwitch {
    /// 按钮只露出一枚图标，名称与悬停说明写出当前档位（「主题：跟随系统」）。首帧按 Auto 写，接管后随 `mode` 改。
    fn current_names(&self, ctx: &ClosureCtx<'_>, label: &str) -> CurrentNames {
        let name = |text: String| {
            ctx.sdui_with(
                "sdui-theme-current",
                &[("label", label.into()), ("mode", text.into())],
            )
        };
        let named: Vec<(ThemeMode, String)> = self
            .options
            .iter()
            .map(|(mode, text)| (*mode, name(text.get(ctx))))
            .collect();
        let initial = named
            .iter()
            .find(|(mode, _)| *mode == ThemeMode::System)
            .map_or_else(|| label.to_owned(), |(_, text)| text.clone());
        let quote = |text: &str| serde_json::to_string(text).expect("theme label serializes");
        let expression = named.iter().rev().fold(quote(label), |rest, (mode, text)| {
            format!("mode === '{}' ? {} : {rest}", mode.value(), quote(text))
        });
        CurrentNames {
            initial,
            expression,
        }
    }
}

impl Default for ThemeSwitch {
    fn default() -> Self {
        Self::make()
    }
}

/// 按钮上只露出当前档位的图标。三枚均标 `x-cloak`，接管后由 `x-show` 直接显出当前偏好，避免非系统偏好首帧闪现系统图标。
fn render_trigger_icon(mode: ThemeMode, sink: &mut RenderSink<'_>) {
    let value = mode.value();
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::THEME_SWITCH_ICON.default_classes());
    sink.buf
        .push_static("\" aria-hidden=\"true\" x-show=\"mode === '");
    sink.buf.push_static(value);
    sink.buf.push_static("'\" x-cloak=\"\">");
    icon(mode).render_to(sink);
    sink.buf.push_static("</span>");
}

/// 当前档写 `aria-current`，menuitem 不允许 `aria-checked`，Menu 的漫游与收起只认 `role="menuitem"`。
fn render_option(mode: ThemeMode, label: &str, sink: &mut RenderSink<'_>) {
    let value = mode.value();
    let current = if mode == ThemeMode::System {
        "true"
    } else {
        "false"
    };
    let attrs = AttrBag::new()
        .attr("type", "button")
        .class("kxed-menu-item")
        .class(ElementKind::THEME_SWITCH_OPTION.default_classes())
        .role("menuitem")
        .tabindex(-1)
        .data("kxed-theme-option", value)
        .aria("current", current)
        .attr("x-bind:aria-current", format!("mode === '{value}'"))
        .attr("x-on:click", format!("mode = $theme.set('{value}')"));
    sink.buf.push_static("<button");
    attrs.write_to(sink.buf);
    sink.buf.push_static("><span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::THEME_SWITCH_ICON.default_classes());
    sink.buf.push_static("\" aria-hidden=\"true\">");
    icon(mode).render_to(sink);
    sink.buf
        .push_static("</span><span class=\"kxed-menu-label\">");
    sink.buf.push_escaped(label);
    sink.buf.push_static("</span></button>");
}

fn icon(mode: ThemeMode) -> PreEscaped<String> {
    match mode {
        ThemeMode::Light => crate::sdui::icons::sun(),
        ThemeMode::Dark => crate::sdui::icons::moon(),
        ThemeMode::System => crate::sdui::icons::monitor(),
    }
}
