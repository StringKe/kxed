//! 控件约束属性派生的隐含校验规则：与显式 `Rule` 共用同一份判定与文案，但不触碰 `Schema::bind` 的显式规则禁令。

mod client;

use super::Field;
use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::value::cell_text;
use crate::sdui::MessageArg;
use serde_json::Value;

#[derive(Clone)]
pub(crate) enum FieldConstraint {
    Numeric,
    Integer,
    MinLength(Closure<usize>),
    MaxLength(Closure<usize>),
    MinValue(Closure<String>),
    MaxValue(Closure<String>),
    Step {
        step: Closure<String>,
        base: Option<Closure<String>>,
    },
    DateMin(Closure<String>),
    DateMax(Closure<String>),
    DisabledDates(Closure<Vec<String>>),
}

impl FieldConstraint {
    fn same_slot(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    fn is_numeric_bound(&self) -> bool {
        matches!(
            self,
            Self::MinValue(_) | Self::MaxValue(_) | Self::Step { .. }
        )
    }
}

impl Field {
    pub(crate) fn set_constraint(&mut self, constraint: FieldConstraint) {
        self.constraints
            .retain(|existing| !existing.same_slot(&constraint));
        self.constraints.push(constraint);
    }

    pub(crate) fn remove_integer_constraint(&mut self) {
        self.constraints
            .retain(|existing| !matches!(existing, FieldConstraint::Integer));
    }

    pub(crate) fn has_integer_constraint(&self) -> bool {
        self.constraints
            .iter()
            .any(|constraint| matches!(constraint, FieldConstraint::Integer))
    }

    pub(crate) fn remove_step_constraint(&mut self) {
        self.constraints
            .retain(|existing| !matches!(existing, FieldConstraint::Step { .. }));
    }

    pub(super) fn validate_constraints(
        &self,
        value: Option<&Value>,
        ctx: &ClosureCtx<'_>,
        messages: &mut Vec<String>,
    ) {
        let text = cell_text(value);
        let has_integer = self.has_integer_constraint();
        let has_numeric_gate = has_integer
            || self
                .constraints
                .iter()
                .any(|constraint| matches!(constraint, FieldConstraint::Numeric));
        let non_numeric = has_numeric_gate && number_of(value, &text).is_none();

        for constraint in &self.constraints {
            if has_integer && matches!(constraint, FieldConstraint::Numeric) {
                continue;
            }
            if non_numeric && constraint.is_numeric_bound() {
                continue;
            }
            if self.covered_by_explicit(constraint, ctx) {
                continue;
            }
            if let Some(message) = self.check_constraint(constraint, value, &text, ctx) {
                if !messages.contains(&message) {
                    messages.push(message);
                }
            }
        }
    }

    pub(super) fn covered_by_explicit(
        &self,
        constraint: &FieldConstraint,
        ctx: &ClosureCtx<'_>,
    ) -> bool {
        let has = |keys: &[&str]| self.rules.iter().any(|rule| keys.contains(&rule.key()));
        match constraint {
            FieldConstraint::Numeric => has(&["numeric", "integer"]),
            FieldConstraint::Integer => has(&["integer"]),
            FieldConstraint::MinLength(_) => has(&["min_length", "size"]),
            FieldConstraint::MaxLength(_) => has(&["max_length", "size"]),
            FieldConstraint::MinValue(_) => has(&["min_value", "between"]),
            FieldConstraint::MaxValue(_) => has(&["max_value", "between"]),
            FieldConstraint::Step { step, base } => {
                if has(&["multiple_of"]) {
                    return true;
                }
                let base_val = base
                    .as_ref()
                    .and_then(|closure| parse_finite(&closure.get(ctx)))
                    .unwrap_or(0.0);
                has(&["integer"])
                    && parse_step(&step.get(ctx)).is_some_and(|s| (s - 1.0).abs() < 1e-12)
                    && base_val.abs() < 1e-12
            }
            FieldConstraint::DateMin(_) => has(&["date_min"]),
            FieldConstraint::DateMax(_) => has(&["date_max"]),
            FieldConstraint::DisabledDates(_) => has(&["disabled_dates"]),
        }
    }

    fn check_constraint(
        &self,
        constraint: &FieldConstraint,
        value: Option<&Value>,
        text: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Option<String> {
        let number = MessageArg::Number;
        match constraint {
            FieldConstraint::Numeric => number_of(value, text)
                .is_none()
                .then(|| self.message_for("numeric", &ctx.sdui("sdui-rule-numeric"), ctx)),
            FieldConstraint::Integer => (!is_integer(value, text))
                .then(|| self.message_for("integer", &ctx.sdui("sdui-rule-integer"), ctx)),
            FieldConstraint::MinLength(min) => {
                let min = min.get(ctx);
                (length_of(value, text) < min).then(|| {
                    let default =
                        ctx.sdui_with("sdui-rule-min-length", &[("min", number(min as f64))]);
                    self.message_for("min_length", &default, ctx)
                })
            }
            FieldConstraint::MaxLength(max) => {
                let max = max.get(ctx);
                (length_of(value, text) > max).then(|| {
                    let default =
                        ctx.sdui_with("sdui-rule-max-length", &[("max", number(max as f64))]);
                    self.message_for("max_length", &default, ctx)
                })
            }
            FieldConstraint::MinValue(min) => {
                let min = parse_finite(&min.get(ctx))?;
                (!number_of(value, text).is_some_and(|n| n >= min)).then(|| {
                    let default = ctx.sdui_with("sdui-rule-min-value", &[("min", number(min))]);
                    self.message_for("min_value", &default, ctx)
                })
            }
            FieldConstraint::MaxValue(max) => {
                let max = parse_finite(&max.get(ctx))?;
                (!number_of(value, text).is_some_and(|n| n <= max)).then(|| {
                    let default = ctx.sdui_with("sdui-rule-max-value", &[("max", number(max))]);
                    self.message_for("max_value", &default, ctx)
                })
            }
            FieldConstraint::Step { step, base } => {
                let step = parse_step(&step.get(ctx))?;
                let base = base
                    .as_ref()
                    .and_then(|closure| parse_finite(&closure.get(ctx)))
                    .unwrap_or(0.0);
                let (min_bound, max_bound) = self.numeric_bounds(ctx);
                let ok = number_of(value, text).is_some_and(|n| {
                    is_step_aligned(n, step, base)
                        || min_bound.is_some_and(|bound| (n - bound).abs() < 1e-9)
                        || max_bound.is_some_and(|bound| (n - bound).abs() < 1e-9)
                });
                (!ok).then(|| {
                    let default = ctx.sdui_with("sdui-rule-multiple-of", &[("step", number(step))]);
                    self.message_for("multiple_of", &default, ctx)
                })
            }
            FieldConstraint::DateMin(min) => {
                let floor = min.get(ctx);
                let floor = floor.trim();
                (!floor.is_empty() && !date_not_before(text.trim(), floor)).then(|| {
                    let default = ctx.sdui_with("sdui-rule-date-before", &[("date", floor.into())]);
                    self.message_for("date_min", &default, ctx)
                })
            }
            FieldConstraint::DateMax(max) => {
                let ceiling = max.get(ctx);
                let ceiling = ceiling.trim();
                (!ceiling.is_empty() && !date_not_after(text.trim(), ceiling)).then(|| {
                    let default =
                        ctx.sdui_with("sdui-rule-date-after", &[("date", ceiling.into())]);
                    self.message_for("date_max", &default, ctx)
                })
            }
            FieldConstraint::DisabledDates(dates) => {
                let blocked = dates.get(ctx);
                let day = text.trim().split('T').next().unwrap_or("");
                (!blocked.is_empty() && blocked.iter().any(|entry| entry == day))
                    .then(|| self.message_for("disabled_dates", &ctx.sdui("sdui-rule-in"), ctx))
            }
        }
    }

    pub(super) fn numeric_bounds(&self, ctx: &ClosureCtx<'_>) -> (Option<f64>, Option<f64>) {
        let mut min = None;
        let mut max = None;
        for constraint in &self.constraints {
            match constraint {
                FieldConstraint::MinValue(bound) => min = parse_finite(&bound.get(ctx)),
                FieldConstraint::MaxValue(bound) => max = parse_finite(&bound.get(ctx)),
                _ => {}
            }
        }
        (min, max)
    }

    pub(super) fn numeric_bounds_constant(
        &self,
        ctx: &ClosureCtx<'_>,
    ) -> (Option<f64>, Option<f64>) {
        let mut min = None;
        let mut max = None;
        for constraint in &self.constraints {
            match constraint {
                FieldConstraint::MinValue(bound) if bound.is_constant() => {
                    min = parse_finite(&bound.get(ctx));
                }
                FieldConstraint::MaxValue(bound) if bound.is_constant() => {
                    max = parse_finite(&bound.get(ctx));
                }
                _ => {}
            }
        }
        (min, max)
    }
}

pub(super) fn parse_finite(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(super) fn parse_step(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("any") {
        return None;
    }
    parse_finite(trimmed).filter(|step| *step > 0.0)
}

fn number_of(value: Option<&Value>, text: &str) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64().filter(|n| n.is_finite()),
        _ => parse_finite(text),
    }
}

fn is_integer(value: Option<&Value>, text: &str) -> bool {
    match value {
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n.fract() == 0.0),
        _ => text.trim().parse::<i64>().is_ok(),
    }
}

fn is_step_aligned(value: f64, step: f64, base: f64) -> bool {
    let ratio = (value - base) / step;
    (ratio - ratio.round()).abs() < 1e-9
}

fn length_of(value: Option<&Value>, text: &str) -> usize {
    match value {
        Some(Value::Array(items)) => items.len(),
        Some(Value::Object(entries)) => entries.len(),
        _ => text.chars().count(),
    }
}

fn date_not_before(actual: &str, floor: &str) -> bool {
    actual.is_empty() || actual >= floor
}

fn date_not_after(actual: &str, ceiling: &str) -> bool {
    if actual.is_empty() {
        return true;
    }
    if ceiling.len() == 10 && actual.contains('T') {
        actual.split('T').next().unwrap_or(actual) <= ceiling
    } else {
        actual <= ceiling
    }
}
