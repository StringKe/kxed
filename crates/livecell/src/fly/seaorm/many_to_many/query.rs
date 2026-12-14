use super::ManyToMany;
use crate::fly::seaorm::{paginate::count_rows, query::record_groups, EntityKey, StoreResult};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{record_loader, Record, RecordPage, SharedRecordSource, TableQuery, Viewer};
use sea_orm::{
    sea_query::{Expr, ExprTrait, JoinType, LockType},
    ColumnTrait, Condition, EntityTrait, IntoActiveModel, QueryFilter, QuerySelect, QueryTrait,
    TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::BTreeSet;

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    J::Model: DeserializeOwned + Serialize + IntoActiveModel<J::ActiveModel> + Sync,
    J::ActiveModel: TryIntoModel<J::Model>,
    EntityKey<R>: Serialize,
    EntityKey<J>: Serialize,
{
    pub async fn list(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        query: &TableQuery,
    ) -> StoreResult<RecordPage> {
        if self.pivot_field == self.related.key_field {
            return Err(
                ResourceError::failed("Pivot and record key fields must be distinct").into(),
            );
        }
        let context = self.context(viewer, owner, LockType::Share).await?;
        let base_select = if query.uses_cursor() {
            self.filter_select(query)?
        } else {
            self.select(query)?
        };
        let mut select = base_select
            .filter(context.related_scope.condition)
            .filter(context.pivot_scope.condition);
        let mut join = Condition::all();
        for (related, pivot) in &self.keys {
            join =
                join.add(Expr::col(related.as_column_ref()).eq(Expr::col(pivot.as_column_ref())));
        }
        QueryTrait::query(&mut select).join(JoinType::InnerJoin, J::default(), join);
        let (rows, total, has_more, cursors) = if query.uses_cursor() {
            let page = self.cursor_rows(&context.db, select, query).await?;
            (page.models, None, None, Some((page.previous, page.next)))
        } else if query.is_simple_pagination() {
            let limit = u64::from(query.per_page());
            let mut rows = select
                .offset(query.offset())
                .limit(limit + 1)
                .select_two_required(J::default())
                .all(&context.db)
                .await?;
            let more = rows.len() as u64 > limit;
            rows.truncate(limit as usize);
            (rows, None, Some(more), None)
        } else {
            let total = count_rows(&context.db, QueryTrait::as_query(&select).clone()).await?;
            // 越过总数的页必然为空：不为 URL 里任意大的页码执行 OFFSET 扫描。
            let rows = if query.offset() >= total {
                Vec::new()
            } else {
                select
                    .offset(query.offset())
                    .limit(u64::from(query.per_page()))
                    .select_two_required(J::default())
                    .all(&context.db)
                    .await?
            };
            (rows, Some(total), None, None)
        };
        let (models, pivots): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let mut keys = BTreeSet::new();
        let mut records = Vec::with_capacity(models.len());
        for (model, pivot) in models.iter().zip(&pivots) {
            let record = self.related.project_record(model)?;
            let key = record.key().to_string();
            if !keys.insert(key.clone()) {
                return Err(ResourceError::builtin(
                    ResourceErrorKind::Conflict,
                    "fly-error-pivot-ambiguous",
                )
                .into());
            }
            let mut value = record.into_value();
            value
                .as_object_mut()
                .expect("validated record projection")
                .insert(
                    self.pivot_field.clone(),
                    self.links.related.project_record(pivot)?.into_value(),
                );
            records.push(Record::new(key, value));
        }
        let groups = query
            .group()
            .map(|group| match self.pivot_column(group.column()) {
                Some(column) => {
                    record_groups::<J>(&pivots, self.links.related.columns[column].column)
                }
                None => record_groups::<R>(&models, self.related.columns[group.column()].column),
            })
            .unwrap_or_default();
        context.db.commit().await?;
        let mut page = RecordPage::new(records).with_groups(groups);
        if let Some(total) = total {
            page = page.with_total(total);
        }
        if let Some(more) = has_more {
            page = page.with_more(more);
        }
        if let Some((previous, next)) = cursors {
            page = page.with_cursors(previous, next);
        }
        Ok(page)
    }

    pub fn records(&self, viewer: &Viewer, owner: EntityKey<O>) -> SharedRecordSource
    where
        EntityKey<O>: Clone + Sync,
    {
        let relation = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let relation = relation.clone();
            let viewer = viewer.clone();
            let owner = owner.clone();
            async move {
                relation
                    .list(&viewer, owner, &query)
                    .await
                    .map_err(|error| ResourceError::from(error).into())
            }
        })
    }
}
