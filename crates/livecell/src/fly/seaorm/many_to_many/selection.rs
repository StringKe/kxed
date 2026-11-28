use super::ManyToMany;
use crate::fly::seaorm::{query::order, EntityKey, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::Denied;
use crate::sdui::{SortDirection, TableQuery};
use sea_orm::{
    Condition, EntityTrait, IntoActiveModel, Iterable, Order, PrimaryKeyToColumn, QueryFilter,
    QueryOrder, Select, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    J::Model: DeserializeOwned + Serialize + IntoActiveModel<J::ActiveModel> + Sync,
    J::ActiveModel: TryIntoModel<J::Model>,
    EntityKey<R>: Serialize,
    EntityKey<J>: Serialize,
{
    pub(super) fn select(&self, query: &TableQuery) -> StoreResult<Select<R>> {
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
        if let Some(group) = query.group() {
            select = self.ordered(select, group.column(), group.direction(), true)?;
        }
        if let Some(sort) = query.sort() {
            select = self.ordered(select, sort.column(), sort.direction(), false)?;
        }
        for key in R::PrimaryKey::iter() {
            select = select.order_by(key.into_column(), Order::Asc);
        }
        Ok(select)
    }

    fn ordered(
        &self,
        select: Select<R>,
        field: &str,
        direction: SortDirection,
        grouping: bool,
    ) -> StoreResult<Select<R>> {
        Ok(match self.pivot_column(field) {
            Some(column) => select.order_by(
                self.links
                    .related
                    .column(column, |rule| if grouping { rule.group } else { rule.sort })?
                    .column,
                order(direction),
            ),
            None => select.order_by(
                self.related
                    .column(field, |rule| if grouping { rule.group } else { rule.sort })?
                    .column,
                order(direction),
            ),
        })
    }
}
