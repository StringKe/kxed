mod plan;

pub(super) use plan::{CursorColumn, CursorPlan, CursorRows};

use super::{query::typed_value, EntityKey, SeaOrmStore, StoreResult};
use kxed_livecell_sdui::{SortDirection, TableQuery};
use sea_orm::{
    sea_query::sea_value_to_json_value, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel,
    Iterable, ModelTrait, PrimaryKeyToColumn, QueryTrait, Select, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    pub(super) async fn cursor_rows<C: ConnectionTrait>(
        &self,
        db: &C,
        mut select: Select<E>,
        query: &TableQuery,
    ) -> StoreResult<CursorRows<E::Model>> {
        let mut columns = Vec::new();
        if let Some(group) = query.group() {
            columns.push((
                self.column(group.column(), |rule| rule.group)?.column,
                group.direction(),
            ));
        }
        if let Some(sort) = query.sort() {
            columns.push((
                self.column(sort.column(), |rule| rule.sort)?.column,
                sort.direction(),
            ));
        }
        for key in E::PrimaryKey::iter() {
            columns.push((key.into_column(), SortDirection::Ascending));
        }
        let plan = CursorPlan::new(
            query,
            json!([E::default().schema_name(), E::default().table_name()]),
            columns
                .iter()
                .map(|(column, direction)| {
                    CursorColumn::new(*column, column.json_key(), *direction)
                })
                .collect(),
        )?;
        let values = plan
            .boundary()
            .map(|values| {
                columns
                    .iter()
                    .zip(values)
                    .map(|((column, _), value)| {
                        typed_value::<E>(*column, value.clone()).map_err(|_| {
                            crate::ResourceError::denied("Invalid cursor value").into()
                        })
                    })
                    .collect::<StoreResult<Vec<_>>>()
            })
            .transpose()?;
        plan.apply(QueryTrait::query(&mut select), values);
        let models = select.all(db).await?;
        plan.finish(models, |model| {
            columns
                .iter()
                .map(|(column, _)| sea_value_to_json_value(&model.get(*column)))
                .collect()
        })
    }
}
