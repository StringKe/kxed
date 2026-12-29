//! Slider 字段：Mantine 风格自定义滑块，不渲染浏览器原生 `<input type="range">` 与 `<datalist>`。
//! 值通过隐藏 `<input type="hidden">` 载体随表单提交并与 Livecell 双向同步，拖拽与键盘步进由 `web/src/components/slider/slider.ts` 负责。

use crate::sdui::schema::{
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure, Size,
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

const SLIDER_ROOT: ElementKind = ElementKind::new("kxed-slider-root");
const SLIDER_TRACK: ElementKind = ElementKind::new("kxed-slider-track");
const SLIDER_BAR: ElementKind = ElementKind::new("kxed-slider-bar");
const SLIDER_MARK: ElementKind = ElementKind::new("kxed-slider-mark");
const SLIDER_THUMB: ElementKind = ElementKind::new("kxed-slider-thumb");
const SLIDER_TOOLTIP: ElementKind = ElementKind::new("kxed-slider-tooltip");

/// 刻度来源。`Auto` 按 step 均分并封顶，避免 step 很小时铺出过密刻度。
#[derive(Clone)]
enum Pips {
    None,
    Auto,
    At(Vec<(Closure<String>, Option<Closure<String>>)>),
}

const MAX_AUTO_PIPS: usize = 11;

pub struct Slider {
    pub(super) field: Field,
    value: Option<Closure<String>>,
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
        let min = Closure::value("0".to_string());
        let max = Closure::value("100".to_string());
        let step = Closure::value("1".to_string());
        field.size = Closure::value(Size::Md);
        field.set_constraint(FieldConstraint::Numeric);
        field.set_constraint(FieldConstraint::MinValue(min.clone()));
        field.set_constraint(FieldConstraint::MaxValue(max.clone()));
        field.set_constraint(FieldConstraint::Step {
            step: step.clone(),
            base: Some(min.clone()),
        });
        Self {
            field,
            value: None,
            min,
            max,
            step,
            fill_track: Closure::value(false),
            pips: Pips::None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    pub fn min(mut self, min: impl IntoClosure<String>) -> Self {
        self.min = min.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinValue(self.min.clone()));
        self.field.set_constraint(FieldConstraint::Step {
            step: self.step.clone(),
            base: Some(self.min.clone()),
        });
        self
    }

    pub fn max(mut self, max: impl IntoClosure<String>) -> Self {
        self.max = max.into_closure();
        self.field
            .set_constraint(FieldConstraint::MaxValue(self.max.clone()));
        self
    }

    /// `min` 与 `max` 的合并入口，两端总是一起变，分开写容易漏掉一半。
    pub fn range(mut self, min: impl IntoClosure<String>, max: impl IntoClosure<String>) -> Self {
        self.min = min.into_closure();
        self.max = max.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinValue(self.min.clone()));
        self.field
            .set_constraint(FieldConstraint::MaxValue(self.max.clone()));
        self.field.set_constraint(FieldConstraint::Step {
            step: self.step.clone(),
            base: Some(self.min.clone()),
        });
        self
    }

    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = step.into_closure();
        self.field.set_constraint(FieldConstraint::Step {
            step: self.step.clone(),
            base: Some(self.min.clone()),
        });
        self
    }

    /// 按小数位数推 step：2 位即 `step="0.01"`。之后再调 `step` 会覆盖它，反之亦然。
    pub fn decimal_places(self, places: u8) -> Self {
        self.step(decimal_step(places))
    }

    /// 已走过的轨道着色标记。保留与旧声明面兼容的链式方法。
    pub fn fill_track(self) -> Self {
        self.fill_track_if(true)
    }

    pub fn fill_track_if(mut self, fill: impl IntoClosure<bool>) -> Self {
        self.fill_track = fill.into_closure();
        self
    }

    /// 按 step 均分的刻度点与下方可读标签。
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        // 尺寸只落在滑块上：字段外壳固定 sm，标题与说明不随滑块档位缩放。
        let size = self.field.size.get(ctx);
        let mut field = self.field.clone();
        field.size = Closure::value(Size::Sm);
        let (prepared, value) = field.bind_with_fallback(self.value.as_ref(), "0", ctx);
        let ctx = prepared.ctx();
        let (min, max, step) = (self.min.get(&ctx), self.max.get(&ctx), self.step.get(&ctx));
        let disabled = prepared.field().is_disabled(&ctx);
        let readonly = !disabled && prepared.field().readonly.get(&ctx);
        let interactive = !disabled && !readonly;
        let marks = self.marks(&ctx, &min, &max, &step);
        let fill_pct = fill(&value, &min, &max);
        let current_num = value.trim().parse::<f64>().ok();

        let carrier = prepared
            .choice_control_attributes(ChoiceControlKind::Slider)
            .id(&prepared.name)
            .attr("type", "hidden")
            .name(&prepared.name)
            .attr("value", &value);

        let mut thumb_attrs = prepared
            .accessibility(prepared.labelled(AttrBag::new()), &ctx)
            .data("livecell-invalid-for", ctx.item_path(&prepared.name))
            .class(SLIDER_THUMB.default_classes())
            .role("slider")
            .attr("tabindex", if interactive { "0" } else { "-1" })
            .aria("valuemin", &min)
            .aria("valuemax", &max)
            .aria("valuenow", &value);
        if disabled {
            thumb_attrs = thumb_attrs.aria("disabled", "true");
        }
        if readonly {
            thumb_attrs = thumb_attrs
                .aria("readonly", "true")
                .data("kxed-readonly", "true");
        }

        let mut root_attrs = AttrBag::new()
            .class(SLIDER_ROOT.default_classes())
            .data("livecell-slider", "")
            .data("min", &min)
            .data("max", &max)
            .data("step", &step)
            .attr("style", format!("--kxed-slider-fill:{fill_pct}%"));
        root_attrs = size.apply(root_attrs);
        if self.fill_track.get(&ctx) {
            root_attrs = root_attrs.class(ElementKind::SLIDER_FILLED.default_classes());
        }
        if disabled {
            root_attrs = root_attrs.data("disabled", "true");
        }
        if readonly {
            root_attrs = root_attrs.data("readonly", "true");
        }

        let mark_attrs_list: Vec<(usize, AttrBag)> = marks
            .iter()
            .enumerate()
            .map(|(idx, (mark_val, _))| {
                let pos = fill(mark_val, &min, &max);
                let filled = current_num
                    .zip(mark_val.trim().parse::<f64>().ok())
                    .is_some_and(|(cur, mk)| mk <= cur);
                let mark_attrs = AttrBag::new()
                    .class(SLIDER_MARK.default_classes())
                    .data("kxed-mark-value", mark_val)
                    .data("kxed-filled", if filled { "true" } else { "false" })
                    .attr("style", format!("--kxed-mark-pos:{pos}%"));
                (idx, mark_attrs)
            })
            .collect();

        let marks_ref = &marks;
        let (min_ref, max_ref) = (min.as_str(), max.as_str());
        let control = view! {
            <div ..root_attrs>
                <input ..carrier>
                <div class={SLIDER_TRACK.default_classes()}>
                    <div class={SLIDER_BAR.default_classes()}></div>
                    @for (idx, mark_attrs) in &mark_attrs_list key=*idx {
                        <span ..mark_attrs></span>
                    }
                    <div ..thumb_attrs>
                        <span class={SLIDER_TOOLTIP.default_classes()} aria-hidden="true">{&value}</span>
                    </div>
                </div>
                @if !marks_ref.is_empty() {
                    {Lazy::new(|s| render_labels(marks_ref, min_ref, max_ref, s))}
                }
            </div>
        };
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                crate::sdui::bundles::push_form_widgets(s);
                control.render_to(s);
            },
            sink,
        );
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

fn render_labels(marks: &[(String, String)], min: &str, max: &str, sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <div class={ElementKind::SLIDER_PIPS.default_classes()} aria-hidden="true">
            @for (value, label) in marks key=value.as_str() {
                <span class={ElementKind::SLIDER_PIP.default_classes()} data-kxed-pip-value={value} style=format!("--kxed-mark-pos:{}%", fill(value, min, max))>{label}</span>
            }
        </div>
    });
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
