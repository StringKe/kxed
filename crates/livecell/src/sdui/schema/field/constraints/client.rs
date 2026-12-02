//! 控件约束下发到浏览器 `data-livecell-rules` 的映射，文案与服务端判定逐字一致。

use super::{parse_finite, parse_step, FieldConstraint};
use crate::sdui::schema::field::Field;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::MessageArg;
use serde_json::{Number, Value};

impl Field {
    pub(in crate::sdui::schema::field) fn client_constraints(
        &self,
        ctx: &ClosureCtx<'_>,
        push: &mut impl FnMut(&str, Option<Value>, &str),
    ) {
        let has_integer = self
            .constraints
            .iter()
            .any(|constraint| matches!(constraint, FieldConstraint::Integer));
        for constraint in &self.constraints {
            if has_integer && matches!(constraint, FieldConstraint::Numeric) {
                continue;
            }
            if self.covered_by_explicit(constraint, ctx) {
                continue;
            }
            if let Some((rule, param, message)) = self.publish_constraint(constraint, ctx) {
                push(rule, param, &message);
            }
        }
    }

    fn publish_constraint(
        &self,
        constraint: &FieldConstraint,
        ctx: &ClosureCtx<'_>,
    ) -> Option<(&'static str, Option<Value>, String)> {
        let number = MessageArg::Number;
        match constraint {
            FieldConstraint::Numeric => Some((
                "numeric",
                None,
                self.message_for("numeric", &ctx.sdui("sdui-rule-numeric"), ctx),
            )),
            FieldConstraint::Integer => Some((
                "integer",
                None,
                self.message_for("integer", &ctx.sdui("sdui-rule-integer"), ctx),
            )),
            FieldConstraint::MinLength(min) => {
                if !min.is_constant() {
                    return None;
                }
                let min = min.get(ctx);
                let default = ctx.sdui_with("sdui-rule-min-length", &[("min", number(min as f64))]);
                Some((
                    "min_length",
                    Some(Value::from(min)),
                    self.message_for("min_length", &default, ctx),
                ))
            }
            FieldConstraint::MaxLength(max) => {
                if !max.is_constant() {
                    return None;
                }
                let max = max.get(ctx);
                let default = ctx.sdui_with("sdui-rule-max-length", &[("max", number(max as f64))]);
                Some((
                    "max_length",
                    Some(Value::from(max)),
                    self.message_for("max_length", &default, ctx),
                ))
            }
            FieldConstraint::MinValue(min) => {
                if !min.is_constant() {
                    return None;
                }
                let min = parse_finite(&min.get(ctx))?;
                let default = ctx.sdui_with("sdui-rule-min-value", &[("min", number(min))]);
                Some((
                    "min",
                    Some(Value::Number(json_number(min)?)),
                    self.message_for("min_value", &default, ctx),
                ))
            }
            FieldConstraint::MaxValue(max) => {
                if !max.is_constant() {
                    return None;
                }
                let max = parse_finite(&max.get(ctx))?;
                let default = ctx.sdui_with("sdui-rule-max-value", &[("max", number(max))]);
                Some((
                    "max",
                    Some(Value::Number(json_number(max)?)),
                    self.message_for("max_value", &default, ctx),
                ))
            }
            FieldConstraint::Step { step, base } => {
                if !step.is_constant() || base.as_ref().is_some_and(|b| !b.is_constant()) {
                    return None;
                }
                let step = parse_step(&step.get(ctx))?;
                let base = base
                    .as_ref()
                    .and_then(|closure| parse_finite(&closure.get(ctx)))
                    .unwrap_or(0.0);
                let (min_bound, max_bound) = self.numeric_bounds_constant(ctx);
                let mut payload = serde_json::Map::new();
                payload.insert("step".to_owned(), Value::Number(json_number(step)?));
                payload.insert("base".to_owned(), Value::Number(json_number(base)?));
                if let Some(min) = min_bound.and_then(json_number) {
                    payload.insert("min".to_owned(), Value::Number(min));
                }
                if let Some(max) = max_bound.and_then(json_number) {
                    payload.insert("max".to_owned(), Value::Number(max));
                }
                let default = ctx.sdui_with("sdui-rule-multiple-of", &[("step", number(step))]);
                Some((
                    "step",
                    Some(Value::Object(payload)),
                    self.message_for("multiple_of", &default, ctx),
                ))
            }
            FieldConstraint::DateMin(min) => {
                if !min.is_constant() {
                    return None;
                }
                let floor = min.get(ctx);
                let floor = floor.trim();
                if floor.is_empty() {
                    return None;
                }
                let default = ctx.sdui_with("sdui-rule-date-before", &[("date", floor.into())]);
                Some((
                    "date_min",
                    Some(Value::String(floor.to_owned())),
                    self.message_for("date_min", &default, ctx),
                ))
            }
            FieldConstraint::DateMax(max) => {
                if !max.is_constant() {
                    return None;
                }
                let ceiling = max.get(ctx);
                let ceiling = ceiling.trim();
                if ceiling.is_empty() {
                    return None;
                }
                let default = ctx.sdui_with("sdui-rule-date-after", &[("date", ceiling.into())]);
                Some((
                    "date_max",
                    Some(Value::String(ceiling.to_owned())),
                    self.message_for("date_max", &default, ctx),
                ))
            }
            FieldConstraint::DisabledDates(dates) => {
                if !dates.is_constant() {
                    return None;
                }
                let blocked = dates.get(ctx);
                if blocked.is_empty() {
                    return None;
                }
                Some((
                    "disabled_dates",
                    Some(Value::Array(
                        blocked.into_iter().map(Value::String).collect(),
                    )),
                    self.message_for("disabled_dates", &ctx.sdui("sdui-rule-in"), ctx),
                ))
            }
        }
    }
}

fn json_number(value: f64) -> Option<Number> {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        Some(Number::from(value as i64))
    } else {
        Number::from_f64(value)
    }
}
