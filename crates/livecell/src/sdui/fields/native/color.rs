//! 自定义取色器：Mantine 风格圆角色块触发器、可编辑 `#RRGGBB` 文本框与 2D 色板/色相滑轨/预设色卡浮层。
//! 彻底不渲染浏览器原生 `<input type="color">`，由 `custom-color-time.ts` 维护 HSV <-> HEX 双向同步。

use crate::sdui::fields::autocomplete::listbox::slide_motion;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

const COLOR_PICKER: ElementKind = ElementKind::new("kxed-color-picker");
const COLOR_TRIGGER: ElementKind = ElementKind::new("kxed-color-swatch-trigger");
const COLOR_SWATCH: ElementKind = ElementKind::new("kxed-color-swatch");
const COLOR_POPOVER: ElementKind = ElementKind::new("kxed-picker-popup kxed-color-popover");
const COLOR_SATURATION: ElementKind = ElementKind::new("kxed-color-saturation");
const COLOR_SAT_WHITE: ElementKind = ElementKind::new("kxed-color-saturation-white");
const COLOR_SAT_BLACK: ElementKind = ElementKind::new("kxed-color-saturation-black");
const COLOR_THUMB: ElementKind = ElementKind::new("kxed-color-thumb");
const COLOR_HUE: ElementKind = ElementKind::new("kxed-color-hue");
const COLOR_HUE_THUMB: ElementKind = ElementKind::new("kxed-color-hue-thumb");
const COLOR_SWATCHES: ElementKind = ElementKind::new("kxed-color-swatches");
const COLOR_SWATCH_ITEM: ElementKind = ElementKind::new("kxed-color-swatch-item");

/// Mantine 风格 14 色常用预设色卡。
const PRESET_SWATCHES: [&str; 14] = [
    "#2e2e2e", "#868e96", "#fa5252", "#e64980", "#be4bdb", "#7950f2", "#4c6ef5", "#228be6",
    "#15aabf", "#12b886", "#40c057", "#82c91e", "#fab005", "#fd7e14",
];

pub struct ColorPicker {
    pub(crate) field: Field,
    value: Closure<String>,
}

impl ColorPicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::COLOR_INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let interactive = prepared.field().is_interactive(&ctx);
        let parsed = parse_hex_hsv(&value);
        let normalized = parsed.as_ref().map(|(hex, _, _, _)| hex.as_str());
        let (hue, sat, val) = parsed
            .as_ref()
            .map_or((210.0, 85.0, 90.0), |(_, h, s, v)| (*h, *s, *v));
        let popover_id = format!("{}-popover", prepared.name);

        let mut swatch = HtmlSpan::new()
            .class(COLOR_SWATCH.default_classes())
            .data("kxed-color-preview", "");
        if let Some(hex) = normalized {
            swatch = swatch.attr("style", format!("background-color:{hex}"));
        }

        let mut trigger = HtmlButton::new()
            .r#type("button")
            .class(COLOR_TRIGGER.default_classes())
            .attr("x-on:click", "open = !open")
            .attr("x-bind:aria-expanded", "open")
            .aria("controls", &popover_id)
            .aria("label", prepared.field().attribute_name(&ctx))
            .child(swatch);
        if !interactive {
            trigger = trigger.disabled();
        }

        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .name(&prepared.name)
            .value(&value)
            .autocomplete("off")
            .attr("spellcheck", "false")
            .maxlength(7);
        if prepared.field().placeholder.is_none() {
            input = input.placeholder("#RRGGBB");
        }
        if interactive {
            input = input
                .attr("x-on:focus", "open = true")
                .attr("x-on:click", "open = true");
        }

        let mut wrap = HtmlDiv::new().class(ElementKind::INPUT_WRAP.default_classes());
        if let Some(prefix) = &prepared.field().prefix {
            wrap = wrap.child(affix(prefix.get(&ctx)));
        }
        wrap = wrap.child(trigger).child(input);
        if let Some(suffix) = &prepared.field().suffix {
            wrap = wrap.child(affix(suffix.get(&ctx)));
        }

        let saturation = HtmlDiv::new()
            .class(COLOR_SATURATION.default_classes())
            .data("kxed-color-sat", "")
            .role("application")
            .attr("tabindex", if interactive { "0" } else { "-1" })
            .aria("label", ctx.sdui("sdui-color-saturation"))
            .attr(
                "style",
                format!(
                    "--kxed-color-hue:{hue:.0};--kxed-color-x:{sat:.2}%;--kxed-color-y:{:.2}%",
                    100.0 - val
                ),
            )
            .child(HtmlDiv::new().class(COLOR_SAT_WHITE.default_classes()))
            .child(HtmlDiv::new().class(COLOR_SAT_BLACK.default_classes()))
            .child(HtmlDiv::new().class(COLOR_THUMB.default_classes()));

        let hue_slider = HtmlDiv::new()
            .class(COLOR_HUE.default_classes())
            .data("kxed-color-hue", "")
            .role("slider")
            .attr("tabindex", if interactive { "0" } else { "-1" })
            .aria("label", ctx.sdui("sdui-color-hue"))
            .aria("valuemin", "0")
            .aria("valuemax", "360")
            .aria("valuenow", format!("{hue:.0}"))
            .attr(
                "style",
                format!(
                    "--kxed-color-hue:{hue:.0};--kxed-color-hue-pct:{:.2}%",
                    hue / 360.0 * 100.0
                ),
            )
            .child(HtmlDiv::new().class(COLOR_HUE_THUMB.default_classes()));

        let swatches = HtmlDiv::new()
            .class(COLOR_SWATCHES.default_classes())
            .children(PRESET_SWATCHES.iter().map(|hex| {
                let pressed = normalized.is_some_and(|current| current.eq_ignore_ascii_case(hex));
                let mut item = HtmlButton::new()
                    .r#type("button")
                    .class(COLOR_SWATCH_ITEM.default_classes())
                    .data("kxed-color-swatch", *hex)
                    .aria("label", *hex)
                    .aria("pressed", if pressed { "true" } else { "false" })
                    .attr("style", format!("background-color:{hex}"));
                if !interactive {
                    item = item.disabled();
                }
                item.to_html()
            }));

        let popover = slide_motion(HtmlDiv::new())
            .id(&popover_id)
            .class(COLOR_POPOVER.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .child(saturation)
            .child(hue_slider)
            .child(swatches);

        let root = HtmlDiv::new()
            .class(COLOR_PICKER.default_classes())
            .data("livecell-key", format!("color-picker:{}", prepared.name))
            .data("livecell-color-picker", "")
            .data("kxed-hue", format!("{hue:.0}"))
            .data("kxed-sat", format!("{sat:.2}"))
            .data("kxed-val", format!("{val:.2}"))
            .attr("x-data", "kxedPicker()")
            .attr("x-on:click.outside", "open = false")
            .attr("x-on:keydown.escape", "escape($event)")
            .child(wrap)
            .child(popover)
            .to_html();

        prepared
            .wrap(root, FieldChrome::Group, None)
            .style(crate::sdui::style!(file: "assets/color-input.css"))
    }
}

/// 解析 `#RGB` 或 `#RRGGBB` 到规范 6 位小写 HEX 与 HSV（`h: 0..360`, `s/v: 0..100`）。
fn parse_hex_hsv(raw: &str) -> Option<(String, f64, f64, f64)> {
    let trimmed = raw.trim().strip_prefix('#')?;
    if !trimmed.is_ascii() {
        return None;
    }
    let (r, g, b) = match trimmed.len() {
        3 => {
            let r = u8::from_str_radix(&trimmed[0..1], 16).ok()?;
            let g = u8::from_str_radix(&trimmed[1..2], 16).ok()?;
            let b = u8::from_str_radix(&trimmed[2..3], 16).ok()?;
            (r * 17, g * 17, b * 17)
        }
        6 => (
            u8::from_str_radix(&trimmed[0..2], 16).ok()?,
            u8::from_str_radix(&trimmed[2..4], 16).ok()?,
            u8::from_str_radix(&trimmed[4..6], 16).ok()?,
        ),
        _ => return None,
    };
    let rf = f64::from(r) / 255.0;
    let gf = f64::from(g) / 255.0;
    let bf = f64::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if (max - rf).abs() < f64::EPSILON {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < f64::EPSILON {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let sat = if max == 0.0 { 0.0 } else { delta / max * 100.0 };
    let val = max * 100.0;
    Some((format!("#{r:02x}{g:02x}{b:02x}"), hue, sat, val))
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}

field_builders!(ColorPicker);

#[cfg(test)]
mod tests {
    use super::ColorPicker;
    use crate::sdui::schema::ClosureCtx;
    use crate::Locale;

    #[test]
    fn color_picker_aria_labels_follow_locale() {
        let field = ColorPicker::make("accent");

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&zh, None))
            .into_string();
        assert!(zh_html.contains("aria-label=\"饱和度与亮度\""), "{zh_html}");
        assert!(zh_html.contains("aria-label=\"色相\""), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&en, None))
            .into_string();
        assert!(
            en_html.contains("aria-label=\"Saturation and brightness\""),
            "{en_html}"
        );
        assert!(en_html.contains("aria-label=\"Hue\""), "{en_html}");
    }

    #[test]
    fn parse_hex_hsv_rejects_non_ascii_without_panic() {
        assert_eq!(super::parse_hex_hsv("#红"), None);
        assert_eq!(super::parse_hex_hsv("#红绿"), None);
        assert_eq!(super::parse_hex_hsv("#a红"), None);
        assert!(super::parse_hex_hsv("#fff").is_some());
        assert!(super::parse_hex_hsv("#228be6").is_some());

        let html = ColorPicker::make("accent")
            .value("#红")
            .render_with_context(&ClosureCtx::empty())
            .into_string();
        assert!(html.contains("value=\"#红\""), "{html}");

        let html6 = ColorPicker::make("accent")
            .value("#红绿")
            .render_with_context(&ClosureCtx::empty())
            .into_string();
        assert!(html6.contains("value=\"#红绿\""), "{html6}");
    }
}
