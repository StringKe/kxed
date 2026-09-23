use super::{record_key, ColumnRule, EntityKey, SeaOrmStore, StoreResult};
use crate::ResourceError;
use kxed_livecell_sdui::{
    cell_text, Record, RecordGroup, RecordPage, SortDirection, TableQuery, Viewer,
};
use sea_orm::{
    sea_query::{sea_value_to_json_value, LikeExpr},
    ActiveModelTrait, ActiveValue, ColumnTrait, Condition, ConnectionTrait, EntityTrait,
    IntoActiveModel, Iterable, ModelTrait, Order, PaginatorTrait, PrimaryKeyToColumn, QueryFilter,
    QueryOrder, QuerySelect, Select, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    pub async fn list(&self, viewer: &Viewer, query: &TableQuery) -> StoreResult<RecordPage> {
        let scope = (self.scope)(viewer.clone()).await?;
        self.list_scoped(&self.db, scope.condition, query).await
    }

    pub(super) async fn list_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        query: &TableQuery,
    ) -> StoreResult<RecordPage> {
        let select = self.query(query)?.filter(condition);
        let (models, total, cursors) = if query.uses_cursor() {
            let page = self.cursor_rows(db, select, query).await?;
            (page.models, None, Some((page.previous, page.next)))
        } else {
            let total = select.clone().count(db).await?;
            let models = select
                .offset(query.offset())
                .limit(u64::from(query.per_page()))
                .all(db)
                .await?;
            (models, Some(total), None)
        };
        let mut records = Vec::with_capacity(models.len());
        for model in &models {
            records.push(self.project_record(model)?);
        }
        let groups = query
            .group()
            .map(|group| {
                let column = self.columns[group.column()].column;
                record_groups::<E>(&models, column)
            })
            .unwrap_or_default();
        let mut page = RecordPage::new(records).with_groups(groups);
        if let Some(total) = total {
            page = page.with_total(total);
        }
        if let Some((previous, next)) = cursors {
            page = page.with_cursors(previous, next);
        }
        Ok(page)
    }

    pub(super) fn project_record(&self, model: &E::Model) -> StoreResult<Record> {
        let key = record_key::<E>(model).to_string();
        let mut value = (self.project)(model);
        let object = value
            .as_object_mut()
            .ok_or_else(|| ResourceError::failed("Record projection must be an object"))?;
        object.insert(self.key_field.clone(), Value::String(key.clone()));
        Ok(Record::new(key, value))
    }

    pub(super) fn query(&self, query: &TableQuery) -> StoreResult<Select<E>> {
        let mut select = E::find();
        if !query.search().is_empty() {
            let search = self
                .search_condition(query.search())
                .ok_or_else(|| ResourceError::denied("Search is not available"))?;
            select = select.filter(search);
        }
        for (name, value) in query.column_searches() {
            select = select.filter(self.column_search(name, value)?);
        }
        for (name, value) in query.filters() {
            select = select.filter(self.column_filter(name, value)?);
        }
        if let Some(group) = query.group() {
            let rule = self.column(group.column(), |rule| rule.group)?;
            select = select.order_by(rule.column, order(group.direction()));
        }
        if let Some(sort) = query.sort() {
            let rule = self.column(sort.column(), |rule| rule.sort)?;
            select = select.order_by(rule.column, order(sort.direction()));
        }
        // 显示列可有重复值，追加完整主键才能让相邻页有确定顺序。
        for key in E::PrimaryKey::iter() {
            select = select.order_by(key.into_column(), Order::Asc);
        }
        Ok(select)
    }

    pub(super) fn search_condition(&self, search: &str) -> Option<Condition> {
        let mut columns = self.columns.values().filter(|rule| rule.search).peekable();
        columns.peek()?;
        Some(columns.fold(Condition::any(), |condition, rule| {
            condition.add(rule.column.like(pattern(search)))
        }))
    }

    pub(super) fn column_search(&self, name: &str, value: &str) -> StoreResult<Condition> {
        let rule = self.column(name, |rule| rule.search)?;
        Ok(Condition::all().add(rule.column.like(pattern(value))))
    }

    pub(super) fn column_filter(&self, name: &str, value: &Value) -> StoreResult<Condition> {
        let rule = self.column(name, |rule| rule.filter)?;
        let values = match value {
            Value::Array(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        let mut condition = Condition::any();
        for value in values {
            let value = typed_value::<E>(rule.column, value.clone())?;
            condition = condition.add(rule.column.eq(value));
        }
        Ok(condition)
    }

    pub(super) fn column(
        &self,
        name: &str,
        allowed: impl FnOnce(&ColumnRule<E::Column>) -> bool,
    ) -> StoreResult<&ColumnRule<E::Column>> {
        self.columns
            .get(name)
            .filter(|rule| allowed(rule))
            .ok_or_else(|| ResourceError::denied("Column is not available for this query").into())
    }
}

pub(super) fn typed_value<E: EntityTrait>(
    column: E::Column,
    value: Value,
) -> StoreResult<sea_orm::Value>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: TryIntoModel<E::Model>,
{
    let data = Value::Object(Map::from_iter([(column.json_key().to_string(), value)]));
    let model = E::ActiveModel::from_json(data)?;
    match model.get(column) {
        ActiveValue::Set(value) | ActiveValue::Unchanged(value) => Ok(value),
        ActiveValue::NotSet => Err(ResourceError::failed("Invalid filter value").into()),
    }
}

fn pattern(search: &str) -> LikeExpr {
    let literal = search
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    LikeExpr::new(format!("%{literal}%")).escape('\\')
}

pub(super) fn order(direction: SortDirection) -> Order {
    match direction {
        SortDirection::Ascending => Order::Asc,
        SortDirection::Descending => Order::Desc,
    }
}

pub(super) fn record_groups<E: EntityTrait>(
    models: &[E::Model],
    column: E::Column,
) -> Vec<RecordGroup> {
    let mut groups = Vec::new();
    let mut start = 0;
    while start < models.len() {
        let value = sea_value_to_json_value(&models[start].get(column));
        let mut end = start + 1;
        while end < models.len() && sea_value_to_json_value(&models[end].get(column)) == value {
            end += 1;
        }
        groups.push(
            RecordGroup::new(value.to_string(), start, end - start)
                .with_label(cell_text(Some(&value))),
        );
        start = end;
    }
    groups
}
