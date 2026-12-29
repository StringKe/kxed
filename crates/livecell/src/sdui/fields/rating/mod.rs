//! Rating 字段：星级评分。选项按分值从低到高输出，样式用原生 radio 的 `:checked` 与 `:has(~ ...)` 点亮「已选星及更低分的星」，键盘语义完全来自浏览器原生 radio 组。
//! `allow_clear` 额外渲染取值为 "0" 的清零项，因为原生 radio 无法靠再次点击取消选中；它排在所有星之前，选中时才不会点亮任何星。

use super::choice::required_group;
use super::pin_input::carrier::without_attrs;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, Style, view};

#[cfg(test)]
mod tests;

const RATING: ElementKind = ElementKind::new("kxed-rating");
const RATING_STAR: ElementKind = ElementKind::new("kxed-rating-star");
const RATING_STAR_HALF: ElementKind = ElementKind::new("kxed-rating-star-half");
const RATING_CLEAR: ElementKind = ElementKind::new("kxed-rating-clear");
const RATING_DISPLAY: ElementKind = ElementKind::new("kxed-rating-display");
const RATING_DISPLAY_STAR: ElementKind = ElementKind::new("kxed-rating-display-star");

fn rating_style() -> Style {
    crate::sdui::style!(file: "assets/rating.css")
}

pub struct Rating {
    pub(super) field: Field,
    value: Option<Closure<String>>,
    count: Closure<u16>,
    allow_half: Closure<bool>,
    allow_clear: Closure<bool>,
    color: Option<Color>,
}

impl Rating {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, RATING_STAR);
        field.assets = std::mem::take(&mut field.assets).styles([rating_style()]);
        Self {
            field,
            value: None,
            count: Closure::value(5u16),
            allow_half: Closure::value(false),
            allow_clear: Closure::value(false),
            color: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    /// 满分对应的星数，默认 5。
    pub fn count(mut self, count: impl IntoClosure<u16>) -> Self {
        self.count = count.into_closure();
        self
    }

    /// 允许半星取值，精度从整星变为 0.5。
    pub fn allow_half(self) -> Self {
        self.allow_half_if(true)
    }

    pub fn allow_half_if(mut self, allow: impl IntoClosure<bool>) -> Self {
        self.allow_half = allow.into_closure();
        self
    }

    /// 额外渲染一个取值为 "0" 的清零项：原生 radio 组本身不支持再次点击取消选中。
    pub fn allow_clear(self) -> Self {
        self.allow_clear_if(true)
    }

    pub fn allow_clear_if(mut self, allow: impl IntoClosure<bool>) -> Self {
        self.allow_clear = allow.into_closure();
        self
    }

    /// 已选星的颜色，默认取主题的 warning 色。
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind_with_fallback(self.value.as_ref(), "0", ctx);
        let ctx = prepared.ctx();
        let count = self.count.get(&ctx).max(1);
        let selected = value.trim().parse::<f64>().unwrap_or(0.0);
        if prepared.field().readonly.get(&ctx) {
            let color = self.color;
            prepared.wrap(
                Lazy(|s: &mut crate::RenderSink<'_>| render_display(count, selected, color, s)),
                FieldChrome::Group,
                None,
                sink,
            );
            return;
        }
        let allow_half = self.allow_half.get(&ctx);
        let allow_clear = self.allow_clear.get(&ctx);
        let base_attrs = without_attrs(&prepared.control_attributes(), &["aria-required"]);
        let field_name = prepared.name.clone();
        let clear_label = allow_clear.then(|| ctx.sdui("sdui-rating-clear"));
        let steps = u32::from(count) * if allow_half { 2 } else { 1 };
        let mut group = prepared
            .labelled(AttrBag::new())
            .class(RATING.default_classes());
        if let Some(color) = self.color {
            group = group.attr("style", format!("--kxed-rating-color:{}", color.css_var()));
        }
        if allow_half {
            group = group.data("kxed-half", "");
        }
        let (group, _) = required_group(&prepared, group, false);
        let steps_list: Vec<u32> = (1..=steps).collect();
        let base_attrs_ref = &base_attrs;
        let field_name_ref = field_name.as_str();
        prepared.wrap(
            view! {
                <div ..group>
                    {clear_label.as_deref().map(|clear_label| Lazy::new(move |s| {
                        render_clear(base_attrs_ref, field_name_ref, clear_label, selected <= 0.0, s);
                    }))}
                    @for step in &steps_list key=*step {
                        {Lazy::new(|s| {
                            let star_value = f64::from(*step) / if allow_half { 2.0 } else { 1.0 };
                            let text = format_rating(star_value);
                            let half = allow_half && *step % 2 == 1;
                            render_star(
                                base_attrs_ref,
                                field_name_ref,
                                &text,
                                count,
                                half,
                                (selected - star_value).abs() < f64::EPSILON,
                                s,
                            );
                        })}
                    }
                </div>
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

fn render_star(
    base_attrs: &AttrBag,
    field_name: &str,
    text: &str,
    count: u16,
    half: bool,
    checked: bool,
    sink: &mut RenderSink<'_>,
) {
    let id = format!("{field_name}-{text}");
    let mut input = base_attrs
        .clone()
        .class("kxed-sr-only")
        .class("kxed-rating-input")
        .id(&id)
        .attr("type", "radio")
        .name(field_name)
        .attr("value", text);
    if checked {
        input = input.boolean("checked", true);
    }
    let mut label = AttrBag::new()
        .class(RATING_STAR.default_classes())
        .attr("for", &id)
        .data("livecell-key", format!("option:{field_name}:{text}"));
    if half {
        label = label.class(RATING_STAR_HALF.default_classes());
    }
    let sr_text = format!("{text} / {count}");
    sink.render(view! {
        <input ..input>
        <label ..label>
            {crate::sdui::icons::star()}
            <span class="kxed-sr-only">{&sr_text}</span>
        </label>
    });
}

fn render_clear(
    base_attrs: &AttrBag,
    field_name: &str,
    clear_label: &str,
    checked: bool,
    sink: &mut RenderSink<'_>,
) {
    let id = format!("{field_name}-clear");
    let mut input = base_attrs
        .clone()
        .class("kxed-sr-only")
        .class("kxed-rating-input")
        .id(&id)
        .attr("type", "radio")
        .name(field_name)
        .attr("value", "0");
    if checked {
        input = input.boolean("checked", true);
    }
    let label = AttrBag::new()
        .class(RATING_CLEAR.default_classes())
        .attr("for", &id)
        .data("livecell-key", format!("option:{field_name}:0"));
    sink.render(view! {
        <input ..input>
        <label ..label>
            {crate::sdui::icons::x()}
            <span class="kxed-sr-only">{clear_label}</span>
        </label>
    });
}

/// readonly 展示：HTML 的 `readonly` 属性对 radio 没有约束力，因此只读态改渲染一段不可交互的 `role="img"` 星形展示，而不是带 `readonly` 的原生控件。
fn render_display(count: u16, selected: f64, color: Option<Color>, sink: &mut RenderSink<'_>) {
    let mut wrapper = AttrBag::new()
        .class(RATING_DISPLAY.default_classes())
        .role("img")
        .aria("label", format!("{} / {count}", format_rating(selected)));
    if let Some(color) = color {
        wrapper = wrapper.attr("style", format!("--kxed-rating-color:{}", color.css_var()));
    }
    // 半颗星是空星上叠一颗只露起始一半的实心星，与可交互的半星同一种裁切。
    let items: Vec<(u16, AttrBag, bool)> = (1..=count)
        .map(|index| {
            let mut item = AttrBag::new().class(RATING_DISPLAY_STAR.default_classes());
            let unfilled = f64::from(index) - selected;
            let half = unfilled > 0.0 && unfilled < 1.0;
            if unfilled <= 0.0 {
                item = item.data("filled", "");
            } else if half {
                item = item.class(RATING_STAR_HALF.default_classes());
            }
            (index, item, half)
        })
        .collect();
    let fill = AttrBag::new()
        .class(RATING_DISPLAY_STAR.default_classes())
        .data("filled", "");
    let fill = &fill;
    sink.render(view! {
        <span ..wrapper>
            @for (index, item, half) in &items key=*index {
                <span ..item>
                    {crate::sdui::icons::star()}
                    @if *half {
                        <span ..fill>{crate::sdui::icons::star()}</span>
                    }
                </span>
            }
        </span>
    });
}

/// 半星取值固定落在 `.5` 上，避免浮点误差把 "3.5" 写成 "3.4999999999999996"。
fn format_rating(value: f64) -> String {
    let rounded = (value * 2.0).round() / 2.0;
    if (rounded - rounded.trunc()).abs() < f64::EPSILON {
        return (rounded as i64).to_string();
    }
    format!("{rounded}")
}

field_builders!(Rating);
