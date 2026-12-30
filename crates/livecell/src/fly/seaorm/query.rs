use super::{
    ColumnRule, EntityKey, QueryFunnel, SeaOrmStore, StoreResult, paginate::count_rows, record_key,
};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Denied, Invalid};
use crate::sdui::{Record, RecordGroup, RecordPage, SortDirection, TableQuery, Viewer, cell_text};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, Condition, ConnectionTrait, EntityTrait,
    IdenStatic, IntoActiveModel, Iterable, ModelTrait, Order, PrimaryKeyToColumn, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, Select, TryIntoModel, sea_query::sea_value_to_json_value,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    pub async fn list(&self, viewer: &Viewer, query: &TableQuery) -> StoreResult<RecordPage> {
        let visible = self.listed_visibility(query)?;
        let scope = self.resolve_visible(viewer, visible).await?;
        self.list_scoped(&self.db, viewer, scope.condition, query)
            .await
    }

    pub(super) async fn list_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        viewer: &Viewer,
        condition: Condition,
        query: &TableQuery,
    ) -> StoreResult<RecordPage> {
        let Some(base_select) = self.filter_select_for_async(viewer, query).await? else {
            return Ok(empty_page_for(query));
        };
        let (models, total, has_more, cursors) = if query.uses_cursor() {
            // 游标路径由 CursorPlan::apply 统一生成 ORDER BY，避免先拼一遍再 clear_order_by。
            let select = base_select.filter(condition);
            let page = self.cursor_rows(db, select, query).await?;
            (page.models, None, None, Some((page.previous, page.next)))
        } else if query.is_simple_pagination() {
            let select = self.apply_orders(base_select, query)?.filter(condition);
            let limit = u64::from(query.per_page());
            let mut models = select
                .offset(query.offset())
                .limit(limit + 1)
                .all(db)
                .await?;
            let more = models.len() as u64 > limit;
            models.truncate(limit as usize);
            (models, None, Some(more), None)
        } else {
            let select = self.apply_orders(base_select, query)?.filter(condition);
            let total = count_rows(db, QueryTrait::as_query(&select).clone()).await?;
            // 页码来自 URL 且没有上限：越过总数的页必然为空，不让数据库扫过一个巨大的 OFFSET。
            let models = if query.offset() >= total {
                Vec::new()
            } else {
                select
                    .offset(query.offset())
                    .limit(u64::from(query.per_page()))
                    .all(db)
                    .await?
            };
            (models, Some(total), None, None)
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
        if let Some(enricher) = &self.page_enricher
            && !records.is_empty()
        {
            records = enricher(self.db.clone(), viewer.clone(), models, records).await?;
        }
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

    pub(super) fn project_record(&self, model: &E::Model) -> StoreResult<Record> {
        let key = record_key::<E>(model).to_string();
        let mut value = (self.project)(model);
        let object = value
            .as_object_mut()
            .ok_or_else(|| ResourceError::failed("Record projection must be an object"))?;
        if self.deleted_filter.is_some()
            && let Some(column) = self.deleted_at()?
        {
            object
                .entry("deleted_at")
                .or_insert_with(|| json_value(&model.get(column)));
        }
        object.insert(self.key_field.clone(), Value::String(key.clone()));
        Ok(Record::new(key, value))
    }

    pub(super) async fn filter_select_for_async(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<Option<Select<E>>> {
        let select = self.filter_select_for(viewer, query)?;
        let mut funnel = QueryFunnel::new(select);
        for stage in &self.filter_stages {
            funnel = funnel
                .apply_stage_async_only(&self.db, stage, viewer, query)
                .await?;
            if funnel.is_empty() {
                return Ok(None);
            }
        }
        Ok(funnel.into_select())
    }

    pub(super) fn filter_select_for(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<Select<E>> {
        let mut select = E::find();
        if !query.search().is_empty() {
            let search = self
                .search_condition(query.search())
                .ok_or_else(|| ResourceError::builtin(Denied, "fly-error-search-unavailable"))?;
            select = select.filter(search);
        }
        for (name, value) in query.column_searches() {
            select = select.filter(self.column_search(name, value)?);
        }
        // 删除状态键决定的是可见范围，不是列条件。
        let mut handled: std::collections::BTreeSet<&str> =
            self.deleted_filter.as_deref().into_iter().collect();
        for stage in &self.filter_stages {
            if stage.is_triggered(query) {
                for cond in stage.run_sync(viewer, query)? {
                    select = select.filter(cond);
                }
            }
            handled.extend(stage.handled_keys().iter().map(String::as_str));
        }
        for (name, value) in query.filters() {
            if handled.contains(name.as_str()) {
                continue;
            }
            if let Some(cond) = self.column_filter_for(viewer, name, value)? {
                select = select.filter(cond);
            }
        }
        Ok(select)
    }

    fn apply_orders(&self, mut select: Select<E>, query: &TableQuery) -> StoreResult<Select<E>> {
        for (column, direction) in self.order_columns(query)? {
            select = select.order_by(column, order(direction));
        }
        Ok(select)
    }

    /// 统一解析 `group`、多列 `sorts` 与主键 tie-breaker：按列去重且主键方向跟随最后排序/分组键，消除混合方向 filesort。
    pub(super) fn order_columns(
        &self,
        query: &TableQuery,
    ) -> StoreResult<Vec<(E::Column, SortDirection)>> {
        let mut columns = Vec::new();
        let mut seen = Vec::new();
        if let Some(group) = query.group() {
            let column = self.column(group.column(), |rule| rule.group)?.column;
            seen.push(column.as_str());
            columns.push((column, group.direction()));
        }
        if query.sorts().is_empty() {
            if !query.is_default_sort_disabled()
                && let Some((column, direction)) = self.default_sort
                && !seen.contains(&column.as_str())
            {
                seen.push(column.as_str());
                columns.push((column, direction));
            }
        } else {
            for sort in query.sorts() {
                let column = self.column(sort.column(), |rule| rule.sort)?.column;
                if !seen.contains(&column.as_str()) {
                    seen.push(column.as_str());
                    columns.push((column, sort.direction()));
                }
            }
        }
        // 显示列可有重复值，追加未出现的主键列保证确定顺序；方向跟随最后排序键以匹配复合索引反向扫描。
        let tie_direction = columns
            .last()
            .map(|(_, direction)| *direction)
            .unwrap_or(SortDirection::Ascending);
        for key in E::PrimaryKey::iter() {
            let column = key.into_column();
            if !seen.contains(&column.as_str()) {
                seen.push(column.as_str());
                columns.push((column, tie_direction));
            }
        }
        Ok(columns)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn query(&self, query: &TableQuery) -> StoreResult<Select<E>> {
        self.query_for(&Viewer::anonymous(), query)
    }

    #[cfg(any(test, feature = "fuzz"))]
    pub(super) fn query_for(&self, viewer: &Viewer, query: &TableQuery) -> StoreResult<Select<E>> {
        let select = self.filter_select_for(viewer, query)?;
        self.apply_orders(select, query)
    }

    pub(super) fn column(
        &self,
        name: &str,
        allowed: impl FnOnce(&ColumnRule<E::Column>) -> bool,
    ) -> StoreResult<&ColumnRule<E::Column>> {
        self.columns
            .get(name)
            .filter(|rule| allowed(rule))
            .ok_or_else(|| ResourceError::builtin(Denied, "fly-error-column-unavailable").into())
    }
}

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: TryIntoModel<E::Model>,
{
    pub(super) fn typed_value(
        &self,
        column: E::Column,
        value: Value,
    ) -> StoreResult<sea_orm::Value> {
        let data = Map::from_iter([(column.json_key().to_string(), value)]);
        match self.active_model(data)?.get(column) {
            ActiveValue::Set(value) | ActiveValue::Unchanged(value) => Ok(value),
            ActiveValue::NotSet => {
                Err(ResourceError::builtin(Invalid, "fly-error-filter-value").into())
            }
        }
    }

    /// SeaORM `from_json` 用 `sea_value_to_json_value` 补齐缺省字段，非空时间列会得到 serde 无法解析的 SQL 字面量；
    /// 缺省字段先按 `json_value` 填入默认值，转换后恢复为 NotSet。
    pub(super) fn active_model(&self, mut data: Map<String, Value>) -> StoreResult<E::ActiveModel> {
        let defaults = <E::ActiveModel as ActiveModelTrait>::default_values();
        let missing: Vec<E::Column> = E::Column::iter()
            .filter(|column| !data.contains_key(column.json_key()))
            .collect();
        for column in &missing {
            if let ActiveValue::Set(value) = defaults.get(*column) {
                data.insert(column.json_key().to_string(), json_value(&value));
            }
        }
        // 浏览器能把任意 JSON 写进字段，类型不符是输入问题，不是数据库故障。
        let mut model = E::ActiveModel::from_json(Value::Object(data))
            .map_err(|_| ResourceError::builtin(Invalid, "fly-error-field-type"))?;
        for column in missing {
            model.not_set(column);
        }
        Ok(model)
    }
}

/// 时刻按 `DateTimeUtc` 的 RFC 3339 表示写出，与 `from_json` 反序列化 Model 走同一份实现，游标边界与缺省值才能原样往返。
pub(super) fn json_value(value: &sea_orm::Value) -> Value {
    use sea_orm::Value as SeaValue;
    let converted = match value {
        SeaValue::TimeDate(Some(time)) => serde_json::to_value(time),
        SeaValue::TimeTime(Some(time)) => serde_json::to_value(time),
        SeaValue::TimeDateTime(Some(time)) => serde_json::to_value(time),
        SeaValue::TimeDateTimeWithTimeZone(Some(time)) => {
            serde_json::to_value(sea_orm::prelude::DateTimeUtc(*time))
        }
        other => return sea_value_to_json_value(other),
    };
    converted.expect("time values serialize to JSON strings")
}

pub(super) fn order(direction: SortDirection) -> Order {
    match direction {
        SortDirection::Ascending => Order::Asc,
        SortDirection::Descending => Order::Desc,
    }
}

fn empty_page_for(query: &TableQuery) -> RecordPage {
    let page = RecordPage::new(Vec::new());
    if query.uses_cursor() {
        page.with_cursors(None, None)
    } else if query.is_simple_pagination() {
        page.with_more(false)
    } else {
        page.with_total(0)
    }
}

pub(super) fn record_groups<E: EntityTrait>(
    models: &[E::Model],
    column: E::Column,
) -> Vec<RecordGroup> {
    let mut groups = Vec::new();
    let mut start = 0;
    while start < models.len() {
        let value = json_value(&models[start].get(column));
        let mut end = start + 1;
        while end < models.len() && json_value(&models[end].get(column)) == value {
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
