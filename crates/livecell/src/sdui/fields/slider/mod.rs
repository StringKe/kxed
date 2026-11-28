//! Slider 字段：原生 range 输入。填充轨道与刻度都靠 CSS 变量与原生 datalist 实现，因此没有第二套拖拽实现，键盘与辅助技术行为完全由浏览器提供。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDatalist, HtmlDiv, HtmlInput, HtmlOption, HtmlSpan, ToHtml};

/// 刻度来源。`Auto` 按 step 均分并封顶，避免 step 很小时铺出上千个 option。
#[derive(Clone)]
enum Pips {
    None,
    Auto,
    At(Vec<(Closure<String>, Option<Closure<String>>)>),
}

/// 自动刻度的最大条数。再多的刻度在任何视口下都会糊成一条实线。
const MAX_AUTO_PIPS: usize = 11;

pub struct Slider {
    pub(super) field: Field,
    value: Closure<String>,
    min: Closure<String>,
    max: Closure<String>,
    step: Closure<String>,
    fill_track: Closure<bool>,
    pips: Pips,
}

impl Slider {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::SLIDER);
        field.assets = std::mem::take(&mut field.assets)
            .styles([crate::sdui::style!(file: "assets/slider.css")]);
        Self {
            field,
            value: Closure::value("0".to_string()),
            min: Closure::value("0".to_string()),
            max: Closure::value("100".to_string()),
            step: Closure::value("1".to_string()),
            fill_track: Closure::value(false),
            pips: Pips::None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn min(mut self, min: impl IntoClosure<String>) -> Self {
        self.min = min.into_closure();
        self
    }

    pub fn max(mut self, max: impl IntoClosure<String>) -> Self {
        self.max = max.into_closure();
        self
    }

    /// `min` 与 `max` 的合并入口，两端总是一起变，分开写容易漏掉一半。
    pub fn range(mut self, min: impl IntoClosure<String>, max: impl IntoClosure<String>) -> Self {
        self.min = min.into_closure();
        self.max = max.into_closure();
        self
    }

    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = step.into_closure();
        self
    }

    /// 按小数位数推 step：2 位即 `step="0.01"`。之后再调 `step` 会覆盖它，反之亦然。
    pub fn decimal_places(self, places: u8) -> Self {
        self.step(decimal_step(places))
    }

    /// 已走过的轨道着色。服务端只写 `--kxed-slider-fill` 百分比，配色留给主题。
    pub fn fill_track(self) -> Self {
        self.fill_track_if(true)
    }

    pub fn fill_track_if(mut self, fill: impl IntoClosure<bool>) -> Self {
        self.fill_track = fill.into_closure();
        self
    }

    /// 按 step 均分的刻度。原生 datalist 让浏览器自己画刻度线，下面另出一行可读标签。
    pub fn with_pips(mut self) -> Self {
        self.pips = Pips::Auto;
        self
    }

    /// 指定刻度值。标签缺省时用取值本身，因此非均匀刻度也能自己命名。
    pub fn pips_at(mut self, pips: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.pips = Pips::At(
            pips.into_iter()
                .map(|value| (value.into_closure(), None))
                .collect(),
        );
        self
    }

    pub fn pips_labelled<V, L>(mut self, pips: impl IntoIterator<Item = (V, L)>) -> Self
    where
        V: IntoClosure<String>,
        L: IntoClosure<String>,
    {
        self.pips = Pips::At(
            pips.into_iter()
                .map(|(value, label)| (value.into_closure(), Some(label.into_closure())))
                .collect(),
        );
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let (min, max, step) = (self.min.get(&ctx), self.max.get(&ctx), self.step.get(&ctx));
        let list_id = format!("{}-pips", prepared.name);
        let marks = self.marks(&ctx, &min, &max, &step);
        let mut input = HtmlInput::new()
            .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Slider))
            .id(&prepared.name)
            .r#type("range")
            .name(&prepared.name)
            .value(&value)
            .min(&min)
            .max(&max)
            .step(&step);
        if self.fill_track.get(&ctx) {
            input = input
                .class(ElementKind::SLIDER_FILLED.default_classes())
                .attr(
                    "style",
                    format!("--kxed-slider-fill:{}%", fill(&value, &min, &max)),
                );
        }
        if marks.is_empty() {
            return prepared.wrap(input.to_html(), FieldChrome::Group, None);
        }
        let control = Html::fragment([
            input.list(&list_id).to_html(),
            datalist(&list_id, &marks),
            labels(&marks),
        ]);
        prepared.wrap(control, FieldChrome::Group, None)
    }

    fn marks(
        &self,
        ctx: &ClosureCtx<'_>,
        min: &str,
        max: &str,
        step: &str,
    ) -> Vec<(String, String)> {
        match &self.pips {
            Pips::None => Vec::new(),
            Pips::Auto => auto_marks(min, max, step),
            Pips::At(pips) => pips
                .iter()
                .map(|(value, label)| {
                    let value = value.get(ctx);
                    let label = label
                        .as_ref()
                        .map_or_else(|| value.clone(), |label| label.get(ctx));
                    (value, label)
                })
                .collect(),
        }
    }
}

fn datalist(list_id: &str, marks: &[(String, String)]) -> Html {
    HtmlDatalist::new()
        .id(list_id)
        .children(
            marks
                .iter()
                .map(|(value, label)| HtmlOption::new().value(value).label(label).to_html()),
        )
        .to_html()
}

fn labels(marks: &[(String, String)]) -> Html {
    HtmlDiv::new()
        .class(ElementKind::SLIDER_PIPS.default_classes())
        .aria("hidden", "true")
        .children(marks.iter().map(|(_, label)| {
            HtmlSpan::new()
                .class(ElementKind::SLIDER_PIP.default_classes())
                .child(Html::text(label))
                .to_html()
        }))
        .to_html()
}

/// 均分刻度：step 太密时按封顶条数重新取样，取不到数值就不出刻度。
fn auto_marks(min: &str, max: &str, step: &str) -> Vec<(String, String)> {
    let (Ok(min), Ok(max)) = (min.trim().parse::<f64>(), max.trim().parse::<f64>()) else {
        return Vec::new();
    };
    let step = step.trim().parse::<f64>().unwrap_or(1.0);
    if max <= min || step <= 0.0 {
        return Vec::new();
    }
    let steps = ((max - min) / step).round().max(1.0);
    let count = (steps as usize + 1).min(MAX_AUTO_PIPS);
    let stride = (max - min) / (count.saturating_sub(1).max(1)) as f64;
    (0..count)
        .map(|index| {
            let value = trim_number(min + stride * index as f64);
            (value.clone(), value)
        })
        .collect()
}

fn fill(value: &str, min: &str, max: &str) -> String {
    let (Ok(value), Ok(min), Ok(max)) = (
        value.trim().parse::<f64>(),
        min.trim().parse::<f64>(),
        max.trim().parse::<f64>(),
    ) else {
        return "0".to_string();
    };
    if max <= min {
        return "0".to_string();
    }
    trim_number((((value - min) / (max - min)).clamp(0.0, 1.0) * 100.0 * 100.0).round() / 100.0)
}

fn decimal_step(places: u8) -> String {
    if places == 0 {
        return "1".to_string();
    }
    format!("0.{}1", "0".repeat(places.saturating_sub(1) as usize))
}

fn trim_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return (value as i64).to_string();
    }
    value.to_string()
}

field_builders!(Slider);

#[cfg(test)]
mod tests;
