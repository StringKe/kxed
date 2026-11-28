//! Rating 字段：星级评分。选中态靠原生 radio 组的 `:checked` 与倒序 flex 布局的通用兄弟选择器点亮「已选星及更低分的星」，键盘语义完全来自浏览器原生 radio 组。
//! `allow_clear` 额外渲染取值为 "0" 的清零项，因为原生 radio 无法靠再次点击取消选中。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, Color, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, Style, ToHtml};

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
    value: Closure<String>,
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
            value: Closure::value("0".to_string()),
            count: Closure::value(5u16),
            allow_half: Closure::value(false),
            allow_clear: Closure::value(false),
            color: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let count = self.count.get(&ctx).max(1);
        let selected = value.trim().parse::<f64>().unwrap_or(0.0);
        if prepared.field().readonly.get(&ctx) {
            return prepared.wrap(
                display(count, selected, self.color),
                FieldChrome::Group,
                None,
            );
        }
        let allow_half = self.allow_half.get(&ctx);
        let allow_clear = self.allow_clear.get(&ctx);
        let mut options = Vec::new();
        let steps = u32::from(count) * if allow_half { 2 } else { 1 };
        for step in (1..=steps).rev() {
            let star_value = f64::from(step) / if allow_half { 2.0 } else { 1.0 };
            let text = format_rating(star_value);
            let half = allow_half && step % 2 == 1;
            options.push(star(
                &prepared,
                &text,
                count,
                half,
                (selected - star_value).abs() < f64::EPSILON,
            ));
        }
        if allow_clear {
            options.push(clear(&prepared, selected <= 0.0));
        }
        let mut group = HtmlDiv::new()
            .class(RATING.default_classes())
            .role("radiogroup");
        if let Some(color) = self.color {
            group = group.attr("style", format!("--kxed-rating-color:{}", color.css_var()));
        }
        prepared.wrap(group.children(options).to_html(), FieldChrome::Group, None)
    }
}

fn star(
    prepared: &crate::sdui::schema::PreparedField<'_>,
    text: &str,
    count: u16,
    half: bool,
    checked: bool,
) -> Html {
    let id = format!("{}-{text}", prepared.name);
    let mut input = HtmlInput::new()
        .with_attributes(prepared.control_attributes())
        .class("kxed-sr-only")
        .class("kxed-rating-input")
        .id(&id)
        .r#type("radio")
        .name(&prepared.name)
        .value(text);
    if checked {
        input = input.checked();
    }
    let mut label = HtmlLabel::new()
        .class(RATING_STAR.default_classes())
        .r#for(&id)
        .data("livecell-key", format!("option:{}:{text}", prepared.name))
        .child(
            HtmlSpan::new()
                .class("kxed-sr-only")
                .child(Html::text(&format!("{text} / {count}"))),
        );
    if half {
        label = label.class(RATING_STAR_HALF.default_classes());
    }
    Html::fragment([input.to_html(), label.to_html()])
}

fn clear(prepared: &crate::sdui::schema::PreparedField<'_>, checked: bool) -> Html {
    let id = format!("{}-clear", prepared.name);
    let mut input = HtmlInput::new()
        .with_attributes(prepared.control_attributes())
        .class("kxed-sr-only")
        .class("kxed-rating-input")
        .id(&id)
        .r#type("radio")
        .name(&prepared.name)
        .value("0");
    if checked {
        input = input.checked();
    }
    let label = HtmlLabel::new()
        .class(RATING_CLEAR.default_classes())
        .r#for(&id)
        .data("livecell-key", format!("option:{}:0", prepared.name))
        .child(
            HtmlSpan::new()
                .class("kxed-sr-only")
                .child(Html::text(&prepared.ctx().sdui("sdui-rating-clear"))),
        );
    Html::fragment([input.to_html(), label.to_html()])
}

/// readonly 展示：HTML 的 `readonly` 属性对 radio 没有约束力，因此只读态改渲染一段不可交互的 `role="img"` 星形展示，而不是带 `readonly` 的原生控件。
fn display(count: u16, selected: f64, color: Option<Color>) -> Html {
    let stars = (1..=count).map(|index| {
        let mut item = HtmlSpan::new().class(RATING_DISPLAY_STAR.default_classes());
        let filled = f64::from(index) - selected;
        if filled <= 0.0 {
            item = item.data("filled", "");
        } else if filled < 1.0 {
            item = item
                .class(RATING_STAR_HALF.default_classes())
                .data("filled", "");
        }
        item.to_html()
    });
    let mut wrapper = HtmlSpan::new()
        .class(RATING_DISPLAY.default_classes())
        .role("img")
        .aria("label", format!("{} / {count}", format_rating(selected)));
    if let Some(color) = color {
        wrapper = wrapper.attr("style", format!("--kxed-rating-color:{}", color.css_var()));
    }
    wrapper.children(stars).to_html()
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
