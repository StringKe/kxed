//! `SeaOrmStore` 筛选下推的值转换、日期区间与 LIKE/IN 辅助函数。

use super::{ColumnRule, EntityKey, SeaOrmStore, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Denied, Invalid};
use crate::sdui::{cell_text, FilterCondition, FilterOp};
use sea_orm::{
    sea_query::{Expr, LikeExpr, SimpleExpr},
    ColumnTrait, Condition, EntityTrait, IntoActiveModel, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

pub(super) const MAX_IN_VALUES: usize = 100;

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    /// 将 `DateRangeFilter` 的 `<col>_from` / `<col>_to` 按 `ViewerTimezone::current()` 换算为 UTC 半开区间下推。
    pub(super) fn date_range_filter(
        &self,
        rule: &ColumnRule<E::Column>,
        is_from: bool,
        value: &Value,
    ) -> StoreResult<Condition> {
        let raw = cell_text(Some(value));
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Condition::all());
        }
        let range = crate::fly::panel::ViewerTimezone::current()
            .day_utc_range(trimmed)
            .map_err(|_| invalid_filter_value())?;
        let (bound_iso, bound_secs) = if is_from {
            (range.start_iso(), range.start_unix_secs())
        } else {
            (range.end_iso(), range.end_unix_secs())
        };
        let expr = if let Ok(typed) = self
            .typed_value(rule.column, Value::String(bound_iso))
            .or_else(|_| self.typed_value(rule.column, Value::Number(bound_secs.into())))
        {
            if is_from {
                rule.column.gte(typed)
            } else {
                rule.column.lt(typed)
            }
        } else {
            let typed = self.typed_value(rule.column, Value::String(trimmed.to_owned()))?;
            if is_from {
                rule.column.gte(typed)
            } else {
                rule.column.lte(typed)
            }
        };
        Ok(Condition::all().add(expr))
    }

    pub(super) fn range_expr(
        &self,
        column: E::Column,
        op: FilterOp,
        value: &Value,
    ) -> StoreResult<SimpleExpr> {
        if !value.is_null() && !value.is_array() && !value.is_object() {
            if let Ok(typed) = self.typed_filter_value(column, value) {
                return Ok(match op {
                    FilterOp::Gt => column.gt(typed),
                    FilterOp::Gte => column.gte(typed),
                    FilterOp::Lt => column.lt(typed),
                    FilterOp::Lte => column.lte(typed),
                    _ => unreachable!(),
                });
            }
        }
        if let Some(text) = value.as_str() {
            if let Ok(range) =
                crate::fly::panel::ViewerTimezone::current().day_utc_range(text.trim())
            {
                let (bound_iso, bound_secs, use_lt) = match op {
                    FilterOp::Gte => (range.start_iso(), range.start_unix_secs(), false),
                    FilterOp::Lt => (range.start_iso(), range.start_unix_secs(), true),
                    FilterOp::Gt => (range.end_iso(), range.end_unix_secs(), false),
                    FilterOp::Lte => (range.end_iso(), range.end_unix_secs(), true),
                    _ => unreachable!(),
                };
                if let Ok(typed) = self
                    .typed_value(column, Value::String(bound_iso))
                    .or_else(|_| self.typed_value(column, Value::Number(bound_secs.into())))
                {
                    return Ok(if use_lt {
                        column.lt(typed)
                    } else {
                        column.gte(typed)
                    });
                }
            }
        }
        Err(invalid_filter_value().into())
    }

    pub(super) fn in_condition(
        &self,
        rule: &ColumnRule<E::Column>,
        cond: &FilterCondition,
    ) -> StoreResult<Condition> {
        let items = match cond.value.as_ref() {
            Some(Value::Array(items)) => items.as_slice(),
            Some(single) => std::slice::from_ref(single),
            None => return Err(invalid_filter_value().into()),
        };
        if items.len() > MAX_IN_VALUES {
            return Err(invalid_filter_value().into());
        }
        let negated = cond.op == FilterOp::NotIn;
        if items.is_empty() {
            return Ok(Condition::all().add(Expr::val(negated)));
        }
        let mut non_nulls = Vec::with_capacity(items.len());
        let mut has_null = false;
        for item in items {
            if item.is_null() {
                has_null = true;
            } else {
                non_nulls.push(self.typed_filter_value(rule.column, item)?);
            }
        }
        let mut group = if negated {
            Condition::all()
        } else {
            Condition::any()
        };
        if has_null {
            group = group.add(if negated {
                rule.column.is_not_null()
            } else {
                rule.column.is_null()
            });
        }
        if !non_nulls.is_empty() {
            group = group.add(if negated {
                rule.column.is_not_in(non_nulls)
            } else {
                rule.column.is_in(non_nulls)
            });
        }
        Ok(group)
    }

    /// 先按原值反序列化（保留字符串列原始文本与可空列 `null`），失败时将 HTTP 查询串中的布尔/数字字符串回退为对应 JSON 标量。
    pub(super) fn typed_filter_value(
        &self,
        column: E::Column,
        value: &Value,
    ) -> StoreResult<sea_orm::Value> {
        if let Ok(typed) = self.typed_value(column, value.clone()) {
            return Ok(typed);
        }
        if let Some(text) = value.as_str() {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("true") {
                if let Ok(typed) = self.typed_value(column, Value::Bool(true)) {
                    return Ok(typed);
                }
            } else if trimmed.eq_ignore_ascii_case("false") {
                if let Ok(typed) = self.typed_value(column, Value::Bool(false)) {
                    return Ok(typed);
                }
            } else if let Ok(num) = serde_json::from_str::<serde_json::Number>(trimmed) {
                if let Ok(typed) = self.typed_value(column, Value::Number(num)) {
                    return Ok(typed);
                }
            }
        }
        Err(invalid_filter_value().into())
    }
}

pub(super) fn parse_null_flag(value: &Value) -> StoreResult<bool> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(invalid_filter_value().into()),
        },
        _ => Err(invalid_filter_value().into()),
    }
}

/// 转义 SQL `LIKE` 通配符（`\`、`%`、`_`），配合 `ESCAPE '\\'` 避免用户输入变成任意通配匹配。
pub fn escape_like(search: &str) -> String {
    search
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// 构造左锚前缀匹配的索引安全 `LikeExpr`（`escaped%` + `ESCAPE '\\'`），禁止前导 `%`。
pub fn like_prefix_pattern(search: &str) -> LikeExpr {
    LikeExpr::new(format!("{}%", escape_like(search))).escape('\\')
}

/// 构造包含匹配的 `LikeExpr`（`%escaped%` + `ESCAPE '\\'`）。
pub fn like_contains_pattern(search: &str) -> LikeExpr {
    LikeExpr::new(format!("%{}%", escape_like(search))).escape('\\')
}

pub(super) fn contains_pattern(search: &str) -> LikeExpr {
    like_contains_pattern(search)
}

pub(super) fn prefix_pattern(search: &str) -> LikeExpr {
    like_prefix_pattern(search)
}

pub(super) fn column_denied() -> ResourceError {
    ResourceError::builtin(Denied, "fly-error-column-unavailable")
}

pub(super) fn invalid_filter_value() -> ResourceError {
    ResourceError::builtin(Invalid, "fly-error-filter-value")
}
