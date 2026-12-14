use super::ManyToMany;
use crate::fly::seaorm::{query::order, EntityKey, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Denied, Invalid};
use crate::sdui::{FilterMatch, SortDirection, TableQuery};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, IdenStatic, IntoActiveModel, Iterable, PrimaryKeyToColumn,
    QueryFilter, QueryOrder, Select, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};

#[derive(Clone, Copy)]
pub(super) enum RelationColumn<R, J> {
    Related(R),
    Pivot(J),
}

pub(super) type OrderedRelationColumn<R, J> = (RelationColumn<R, J>, String, SortDirection);

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    J::Model: DeserializeOwned + Serialize + IntoActiveModel<J::ActiveModel> + Sync,
    J::ActiveModel: TryIntoModel<J::Model>,
    EntityKey<R>: Serialize,
    EntityKey<J>: Serialize,
{
    pub(super) fn filter_select(&self, query: &TableQuery) -> StoreResult<Select<R>> {
        let mut select = R::find();
        if !query.search().is_empty() {
            let related = self.related.search_condition(query.search());
            let pivot = self.links.related.search_condition(query.search());
            if related.is_none() && pivot.is_none() {
                return Err(ResourceError::builtin(Denied, "fly-error-search-unavailable").into());
            }
            let condition = related
                .into_iter()
                .chain(pivot)
                .fold(Condition::any(), |condition, search| condition.add(search));
            select = select.filter(condition);
        }
        for (field, value) in query.column_searches() {
            let condition = match self.pivot_column(field) {
                Some(column) => self.links.related.column_search(column, value)?,
                None => self.related.column_search(field, value)?,
            };
            select = select.filter(condition);
        }
        for (field, value) in query.filters() {
            let condition = match self.pivot_column(field) {
                Some(column) => self.links.related.column_filter(column, value)?,
                None => self.related.column_filter(field, value)?,
            };
            select = select.filter(condition);
        }
        let conditions = query.conditions();
        if conditions.len() > self.related.max_filter_conditions {
            return Err(ResourceError::builtin(Invalid, "fly-error-filter-value").into());
        }
        if query.filter_match() == FilterMatch::Any
            && (!self.related.allow_filter_or
                || self.related.strict_indexed_filters
                || self.links.related.strict_indexed_filters)
        {
            return Err(ResourceError::builtin(Denied, "fly-error-column-unavailable").into());
        }
        if !conditions.is_empty() {
            let mut combined = match query.filter_match() {
                FilterMatch::All => Condition::all(),
                FilterMatch::Any => Condition::any(),
            };
            for cond in conditions {
                let condition = match self.pivot_column(&cond.field) {
                    Some(column) => self.links.related.single_condition_of(column, cond)?,
                    None => self.related.single_condition_of(&cond.field, cond)?,
                };
                combined = combined.add(condition);
            }
            select = select.filter(combined);
        }
        Ok(select)
    }

    /// 统一解析多对多 `group`、多列 `sorts` 与目标主键 tie-breaker：按 `(是否中间表, 列名)` 去重，主键方向跟随最后排序/分组键。
    pub(super) fn order_columns(
        &self,
        query: &TableQuery,
    ) -> StoreResult<Vec<OrderedRelationColumn<R::Column, J::Column>>> {
        let mut columns = Vec::new();
        let mut seen = Vec::new();
        let fields = query
            .group()
            .map(|group| (group.column(), group.direction(), true))
            .into_iter()
            .chain(
                query
                    .sorts()
                    .iter()
                    .map(|sort| (sort.column(), sort.direction(), false)),
            );
        for (field, direction, grouping) in fields {
            let (column, dedup_key) = match self.pivot_column(field) {
                Some(name) => {
                    let col = self
                        .links
                        .related
                        .column(name, |rule| if grouping { rule.group } else { rule.sort })?
                        .column;
                    (RelationColumn::Pivot(col), (true, col.as_str()))
                }
                None => {
                    let col = self
                        .related
                        .column(field, |rule| if grouping { rule.group } else { rule.sort })?
                        .column;
                    (RelationColumn::Related(col), (false, col.as_str()))
                }
            };
            if !seen.contains(&dedup_key) {
                seen.push(dedup_key);
                columns.push((column, field.to_owned(), direction));
            }
        }
        let tie_direction = columns
            .last()
            .map(|(_, _, direction)| *direction)
            .unwrap_or(SortDirection::Ascending);
        for key in R::PrimaryKey::iter() {
            let col = key.into_column();
            let dedup_key = (false, col.as_str());
            if !seen.contains(&dedup_key) {
                seen.push(dedup_key);
                columns.push((
                    RelationColumn::Related(col),
                    col.json_key().to_owned(),
                    tie_direction,
                ));
            }
        }
        Ok(columns)
    }

    pub(super) fn select(&self, query: &TableQuery) -> StoreResult<Select<R>> {
        let mut select = self.filter_select(query)?;
        for (column, _, direction) in self.order_columns(query)? {
            select = match column {
                RelationColumn::Related(col) => select.order_by(col, order(direction)),
                RelationColumn::Pivot(col) => select.order_by(col, order(direction)),
            };
        }
        Ok(select)
    }
}
