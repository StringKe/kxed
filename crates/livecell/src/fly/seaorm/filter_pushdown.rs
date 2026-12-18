//! `SeaOrmStore` 搜索与扁平筛选条件的 SQL 下推：支持索引安全校验、单列扁平键与固定后缀（`_from`/`_to`/`_min`/`_max`/`_prefix`/`_contains`/`_ne`/`_null`）。

use super::columns::FlatFilterOp;
use super::filter_values::{
    column_denied, contains_pattern, invalid_filter_value, parse_null_flag, prefix_pattern,
    MAX_IN_VALUES,
};
use super::{ColumnRule, EntityKey, SeaOrmStore, SearchMatchMode, StoreResult};
use sea_orm::{
    sea_query::Expr, ColumnTrait, Condition, EntityTrait, IntoActiveModel, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    pub(super) fn search_condition(&self, search: &str) -> Option<Condition> {
        let mut any = Condition::any();
        let mut has_searchable = false;
        let mut added = 0usize;
        for rule in self.columns.values().filter(|rule| rule.search) {
            has_searchable = true;
            if self.strict_indexed_filters
                && (!rule.indexed || rule.search_match == SearchMatchMode::Contains)
            {
                continue;
            }
            let expr = match rule.search_match {
                SearchMatchMode::Contains => rule.column.like(contains_pattern(search)),
                SearchMatchMode::Prefix => rule.column.like(prefix_pattern(search)),
                SearchMatchMode::Exact => {
                    match self.typed_filter_value(rule.column, &Value::String(search.to_owned())) {
                        Ok(typed) => rule.column.eq(typed),
                        Err(_) => continue,
                    }
                }
            };
            any = any.add(expr);
            added += 1;
        }
        if !has_searchable {
            return None;
        }
        if added == 0 {
            return (!self.strict_indexed_filters).then(|| Condition::all().add(Expr::val(false)));
        }
        Some(any)
    }

    pub(super) fn column_search(&self, name: &str, value: &str) -> StoreResult<Condition> {
        let rule = self.column(name, |rule| rule.search)?;
        if self.strict_indexed_filters
            && (!rule.indexed || rule.search_match == SearchMatchMode::Contains)
        {
            return Err(column_denied().into());
        }
        let expr = match rule.search_match {
            SearchMatchMode::Contains => rule.column.like(contains_pattern(value)),
            SearchMatchMode::Prefix => rule.column.like(prefix_pattern(value)),
            SearchMatchMode::Exact => rule
                .column
                .eq(self.typed_filter_value(rule.column, &Value::String(value.to_owned()))?),
        };
        Ok(Condition::all().add(expr))
    }

    pub(super) fn column_filter_for(
        &self,
        viewer: &crate::sdui::Viewer,
        name: &str,
        value: &Value,
    ) -> StoreResult<Option<Condition>> {
        if let Some(custom) = self.custom_filters.get(name) {
            return custom(viewer, value);
        }
        self.column_filter(name, value).map(Some)
    }

    pub(super) fn column_filter(&self, name: &str, value: &Value) -> StoreResult<Condition> {
        if self.columns.contains_key(name) {
            let rule = self.column(name, |rule| rule.filter)?;
            self.ensure_rule_indexed(rule)?;
            return match value {
                Value::Array(values) => self.flat_in_condition(rule, values),
                scalar => {
                    if !rule.allows_op(FlatFilterOp::Eq) {
                        return Err(column_denied().into());
                    }
                    let typed = self.typed_filter_value(rule.column, scalar)?;
                    Ok(Condition::all().add(rule.column.eq(typed)))
                }
            };
        }
        for (suffix, op) in [
            ("_from", FlatFilterOp::Gte),
            ("_to", FlatFilterOp::Lt),
            ("_min", FlatFilterOp::Gte),
            ("_max", FlatFilterOp::Lte),
            ("_prefix", FlatFilterOp::Prefix),
            ("_contains", FlatFilterOp::Contains),
            ("_ne", FlatFilterOp::Ne),
            ("_null", FlatFilterOp::IsNull),
        ] {
            if let Some(base) = name.strip_suffix(suffix) {
                if self.columns.contains_key(base) {
                    return self.flat_suffix_condition(base, suffix, op, value);
                }
            }
        }
        Err(column_denied().into())
    }

    fn flat_in_condition(
        &self,
        rule: &ColumnRule<E::Column>,
        values: &[Value],
    ) -> StoreResult<Condition> {
        if !rule.allows_op(FlatFilterOp::In) {
            return Err(column_denied().into());
        }
        if values.len() > MAX_IN_VALUES {
            return Err(invalid_filter_value().into());
        }
        if values.is_empty() {
            return Ok(Condition::all().add(Expr::val(false)));
        }
        let mut non_nulls = Vec::with_capacity(values.len());
        let mut has_null = false;
        for value in values {
            if value.is_null() {
                has_null = true;
            } else {
                non_nulls.push(self.typed_filter_value(rule.column, value)?);
            }
        }
        let mut group = Condition::any();
        if has_null {
            group = group.add(rule.column.is_null());
        }
        if !non_nulls.is_empty() {
            group = group.add(rule.column.is_in(non_nulls));
        }
        Ok(group)
    }

    fn flat_suffix_condition(
        &self,
        base: &str,
        suffix: &str,
        op: FlatFilterOp,
        value: &Value,
    ) -> StoreResult<Condition> {
        let rule = self.column(base, |rule| rule.filter)?;
        self.ensure_rule_indexed(rule)?;
        if self.strict_indexed_filters && op == FlatFilterOp::Contains {
            return Err(column_denied().into());
        }
        if suffix == "_to" {
            if !(rule.allows_op(FlatFilterOp::Lt) || rule.allows_op(FlatFilterOp::Lte)) {
                return Err(column_denied().into());
            }
        } else if suffix != "_null" && !rule.allows_op(op) {
            return Err(column_denied().into());
        }
        match suffix {
            "_from" | "_to" => self.date_range_filter(rule, suffix == "_from", value),
            "_min" | "_max" => {
                let op = if suffix == "_min" {
                    FlatFilterOp::Gte
                } else {
                    FlatFilterOp::Lte
                };
                Ok(Condition::all().add(self.range_expr(rule.column, op, value)?))
            }
            "_prefix" | "_contains" => {
                let Some(text) = value.as_str() else {
                    return Err(invalid_filter_value().into());
                };
                if text.is_empty() {
                    return Ok(Condition::all());
                }
                let pat = if suffix == "_prefix" {
                    prefix_pattern(text)
                } else {
                    contains_pattern(text)
                };
                Ok(Condition::all().add(rule.column.like(pat)))
            }
            "_ne" => {
                if value.is_null() {
                    return Ok(Condition::all().add(rule.column.is_not_null()));
                }
                let typed = self.typed_filter_value(rule.column, value)?;
                Ok(Condition::all().add(rule.column.ne(typed)))
            }
            "_null" => {
                let is_null = parse_null_flag(value)?;
                let needed = if is_null {
                    FlatFilterOp::IsNull
                } else {
                    FlatFilterOp::IsNotNull
                };
                if !rule.allows_op(needed) {
                    return Err(column_denied().into());
                }
                Ok(Condition::all().add(if is_null {
                    rule.column.is_null()
                } else {
                    rule.column.is_not_null()
                }))
            }
            _ => unreachable!(),
        }
    }

    fn ensure_rule_indexed(&self, rule: &ColumnRule<E::Column>) -> StoreResult<()> {
        if self.strict_indexed_filters && !rule.indexed {
            return Err(column_denied().into());
        }
        Ok(())
    }
}
