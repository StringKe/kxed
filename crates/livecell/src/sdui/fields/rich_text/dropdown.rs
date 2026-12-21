//! 工具栏里的下拉：正文与标题、文字颜色、背景色、字号、行距。开合与键盘行为用 SDUI Menu 同一份状态，选项只带 `工具:取值`，由工具栏的委托点击执行。

use super::toolbar::{control_attrs, render_described, Toolbar};
use super::RichTextTool;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::{
    icons, push_style, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsrExt,
};

/// 「正文与标题」下拉的 wire 名。它不是工具，由放开的标题级别合成。
const BLOCK: &str = "block";

struct Choice {
    /// 默认项是空串。
    value: &'static str,
    label: String,
    disabled: Option<String>,
}

/// 触发键显示光标所在块的类型；下拉只列放开的标题级别。
pub(super) fn render_headings(tab_stop: bool, toolbar: &Toolbar<'_>, sink: &mut RenderSink<'_>) {
    let mut choices = vec![Choice {
        value: "",
        label: toolbar.ctx.sdui("sdui-richtext-paragraph"),
        disabled: None,
    }];
    for tool in [RichTextTool::Heading2, RichTextTool::Heading3] {
        if toolbar.tools.contains(&tool) {
            choices.push(Choice {
                value: tool.slug(),
                label: toolbar.ctx.sdui(tool.label_key()),
                disabled: Some(format!("off.{}", tool.slug())),
            });
        }
    }
    let label = toolbar.ctx.sdui("sdui-richtext-block");
    let choices = &choices;
    let face = Lazy::new(|s: &mut RenderSink<'_>| {
        for choice in choices {
            let mut attrs = AttrBag::new().attr("x-show", current(BLOCK, choice.value));
            // 脚本接管前先露出「正文」，不闪出一排文字。
            if !choice.value.is_empty() {
                attrs = attrs.attr("x-cloak", "");
            }
            s.render(view! { <span ..attrs>{choice.label.as_str()}</span> });
        }
    });
    let attrs = control_attrs(BLOCK, tab_stop, toolbar)
        .aria("label", &label)
        .class("kxed-rich-text-block");
    render(BLOCK, &label, attrs, face, choices, toolbar, sink);
}

pub(super) fn render_presets(
    tool: RichTextTool,
    icon: PreEscaped<String>,
    values: &[&'static str],
    tab_stop: bool,
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    let slug = tool.slug();
    let label = toolbar.ctx.sdui(tool.label_key());
    let mut choices = vec![Choice {
        value: "",
        label: toolbar.ctx.sdui("sdui-richtext-default"),
        disabled: None,
    }];
    choices.extend(values.iter().map(|value| Choice {
        value,
        label: toolbar.ctx.sdui(&format!("sdui-richtext-{value}")),
        disabled: None,
    }));
    let attrs = control_attrs(slug, tab_stop, toolbar)
        .aria("label", &label)
        .attr("x-bind:data-kxed-active", format!("active.{slug}"));
    render(slug, &label, attrs, icon, &choices, toolbar, sink);
}

fn render(
    slug: &str,
    label: &str,
    trigger: AttrBag,
    face: impl crate::sdui::RenderSsr,
    choices: &[Choice],
    toolbar: &Toolbar<'_>,
    sink: &mut RenderSink<'_>,
) {
    let ids = DropdownIds::new("kxed-rich-text", &format!("{}-{slug}", toolbar.name));
    let trigger = dropdown::trigger(trigger, &ids);
    let button = view! {
        <button ..trigger>
            {face}
            <span class="kxed-rich-text-chevron" aria-hidden="true">{icons::chevron_down()}</span>
        </button>
    }
    .render_to_string();
    let root = dropdown::root(AttrBag::new().class("kxed-menu"), sink);
    let panel = dropdown::panel(
        AttrBag::new()
            .class("kxed-menu-panel kxed-rich-text-menu")
            .data("placement", "bottom-start"),
        &ids,
    );
    sink.render(view! {
        <span ..root>
            {Lazy::new(|s| render_described(label, button.clone(), slug, toolbar, s))}
            <span ..panel>
                {Lazy::new(|s| {
                    for choice in choices {
                        render_choice(slug, choice, s);
                    }
                })}
            </span>
        </span>
    });
    push_style(sink, crate::sdui::menu::menu_style());
}

fn render_choice(slug: &str, choice: &Choice, sink: &mut RenderSink<'_>) {
    let value = choice.value;
    let mut attrs = AttrBag::new()
        .attr("type", "button")
        .class("kxed-menu-item kxed-rich-text-option")
        .role("menuitemradio")
        .tabindex(-1)
        .data("kxed-richtext-option", format!("{slug}:{value}"))
        .aria("checked", "false")
        .attr("x-bind:aria-checked", current(slug, value));
    if let Some(disabled) = &choice.disabled {
        attrs = attrs.attr("x-bind:disabled", disabled);
    }
    // 色块与正文共用同一份取色规则，两种颜色只有属性名不同。
    let swatch = || {
        match slug {
            "textColor" => Some("kxed-text-color"),
            "highlight" => Some("kxed-text-background"),
            _ => None,
        }
        .map(|name| {
            AttrBag::new()
                .class("kxed-rich-text-swatch")
                .aria("hidden", "true")
                .data(name, value)
        })
    };
    let label = choice.label.as_str();
    sink.render(view! {
        <button ..attrs>
            @if let Some(swatch) = swatch() {
                <span ..swatch></span>
            }
            <span class="kxed-menu-label">{label}</span>
            <span class="kxed-rich-text-check" aria-hidden="true">{icons::check()}</span>
        </button>
    });
}

fn current(slug: &str, value: &str) -> String {
    format!("choice.{slug} === '{value}'")
}
