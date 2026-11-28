mod plan;

pub(super) use plan::{CursorColumn, CursorPlan, CursorRows};

use super::{query::json_value, EntityKey, SeaOrmStore, StoreResult};
use crate::sdui::{SortDirection, TableQuery};
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, Iterable, ModelTrait,
    PrimaryKeyToColumn, QueryTrait, Select, TryIntoModel, Value as SqlValue,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

/// 浏览器回传的 cursor 解码并转成列类型后的结果：排序列、计划与 SQL 边界值。
pub(super) struct CursorStart<C> {
    pub columns: Vec<C>,
    pub plan: CursorPlan,
    pub values: Option<Vec<SqlValue>>,
}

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
        let CursorStart {
            columns,
            plan,
            values,
        } = self.cursor_start(query)?;
        plan.apply(QueryTrait::query(&mut select), values);
        let models = select.all(db).await?;
        plan.finish(models, |model| {
            columns
                .iter()
                .map(|column| json_value(&model.get(*column)))
                .collect()
        })
    }

    pub(super) fn cursor_start(&self, query: &TableQuery) -> StoreResult<CursorStart<E::Column>> {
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
                        self.typed_value(*column, value.clone()).map_err(|_| {
                            crate::fly::ResourceError::builtin(
                                crate::fly::ResourceErrorKind::Invalid,
                                "fly-error-cursor-value",
                            )
                            .into()
                        })
                    })
                    .collect::<StoreResult<Vec<_>>>()
            })
            .transpose()?;
        Ok(CursorStart {
            columns: columns.into_iter().map(|(column, _)| column).collect(),
            plan,
            values,
        })
    }
}
