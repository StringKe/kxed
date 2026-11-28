use super::ManyToMany;
use crate::fly::seaorm::{
    cursor::{CursorColumn, CursorPlan, CursorRows},
    query::json_value,
    EntityKey, StoreResult,
};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::Invalid;
use crate::sdui::{SortDirection, TableQuery};
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, Iterable, ModelTrait,
    PrimaryKeyToColumn, QueryTrait, Select, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

enum RelationColumn<R, J> {
    Related(R),
    Pivot(J),
}

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    J::Model: DeserializeOwned + Serialize + IntoActiveModel<J::ActiveModel> + Sync,
    J::ActiveModel: TryIntoModel<J::Model>,
    EntityKey<R>: Serialize,
    EntityKey<J>: Serialize,
{
    pub(super) async fn cursor_rows<C: ConnectionTrait>(
        &self,
        db: &C,
        mut select: Select<R>,
        query: &TableQuery,
    ) -> StoreResult<CursorRows<(R::Model, J::Model)>> {
        let mut columns = Vec::new();
        let mut data_columns = Vec::new();
        let fields = query
            .group()
            .map(|group| (group.column(), group.direction(), true))
            .into_iter()
            .chain(
                query
                    .sort()
                    .map(|sort| (sort.column(), sort.direction(), false)),
            );
        for (field, direction, grouping) in fields {
            match self.pivot_column(field) {
                Some(name) => {
                    let column = self
                        .links
                        .related
                        .column(name, |rule| if grouping { rule.group } else { rule.sort })?
                        .column;
                    columns.push(CursorColumn::new(column, field, direction));
                    data_columns.push(RelationColumn::Pivot(column));
                }
                None => {
                    let column = self
                        .related
                        .column(field, |rule| if grouping { rule.group } else { rule.sort })?
                        .column;
                    columns.push(CursorColumn::new(column, field, direction));
                    data_columns.push(RelationColumn::Related(column));
                }
            }
        }
        for key in R::PrimaryKey::iter() {
            let column = key.into_column();
            columns.push(CursorColumn::new(
                column,
                column.json_key(),
                SortDirection::Ascending,
            ));
            data_columns.push(RelationColumn::Related(column));
        }
        let plan = CursorPlan::new(
            query,
            json!([
                R::default().schema_name(),
                R::default().table_name(),
                J::default().schema_name(),
                J::default().table_name(),
                self.pivot_field
            ]),
            columns,
        )?;
        let values = plan
            .boundary()
            .map(|values| {
                data_columns
                    .iter()
                    .zip(values)
                    .map(|(column, value)| {
                        match column {
                            RelationColumn::Related(column) => {
                                self.related.typed_value(*column, value.clone())
                            }
                            RelationColumn::Pivot(column) => {
                                self.links.related.typed_value(*column, value.clone())
                            }
                        }
                        .map_err(|_| {
                            ResourceError::builtin(Invalid, "fly-error-cursor-value").into()
                        })
                    })
                    .collect::<StoreResult<Vec<_>>>()
            })
            .transpose()?;
        plan.apply(QueryTrait::query(&mut select), values);
        let rows = select.select_two_required(J::default()).all(db).await?;
        plan.finish(rows, |(related, pivot)| {
            data_columns
                .iter()
                .map(|column| {
                    let value = match column {
                        RelationColumn::Related(column) => related.get(*column),
                        RelationColumn::Pivot(column) => pivot.get(*column),
                    };
                    json_value(&value)
                })
                .collect()
        })
    }
}
