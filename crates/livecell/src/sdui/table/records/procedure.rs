//! 列表 procedure 作为表格数据源：`TableQuery` 转成 `ListInput` 的 JSON，`Collection` 转回 `RecordPage`。
//! 列可见性、列顺序与密度只影响展示，不进 input；分组汇总、树形子行与展开行没有 JSON 形状，需要它们的表格保留自定义数据源。

use super::{Record, RecordError, RecordPage, RecordSource, SharedRecordSource};
use crate::live::UNAVAILABLE_MESSAGE;
use crate::sdui::i18n::builtin;
use crate::sdui::table::query::{FilterMatch, TablePagination, TableQuery};
use crate::sdui::{
    EventCtx, Language, LiveError, LiveErrorKind, LiveResult, MountCtx, OwnedProcedures,
};
use serde_json::{json, Map, Value};
use std::future::Future;

const DEFAULT_UNCONFIRMED_MESSAGE: &str =
    "The operation may have taken effect. Check the result before retrying.";
const DEFAULT_FORBIDDEN_MESSAGE: &str = "You do not have permission to do this.";

/// `TableQuery` 对应的 `ListInput`：空搜索与缺省分页不写出，服务端按列表规格判定列名。
pub fn list_input(query: &TableQuery) -> Map<String, Value> {
    let mut input = Map::new();
    if !query.search().is_empty() {
        input.insert("search".into(), query.search().into());
    }
    if !query.column_searches().is_empty() {
        input.insert("col_search".into(), json!(query.column_searches()));
    }
    if !query.sorts().is_empty() {
        let sorts: Vec<Value> = query
            .sorts()
            .iter()
            .map(|sort| json!({"column": sort.column(), "direction": sort.direction().as_str()}))
            .collect();
        input.insert("sort".into(), Value::Array(sorts));
    }
    if let Some(group) = query.group() {
        input.insert("group".into(), group.column().into());
    }
    if !query.filters().is_empty() {
        input.insert("filters".into(), json!(query.filters()));
    }
    if !query.conditions().is_empty() {
        input.insert("filter_rules".into(), json!(query.conditions()));
    }
    if query.filter_match() == FilterMatch::Any {
        input.insert("filter_match".into(), "any".into());
    }
    if let Some(parent) = query.tree_parent() {
        input.insert("parent".into(), parent.into());
    }
    match query.pagination() {
        TablePagination::Page(page) => input.insert("page".into(), (*page).into()),
        TablePagination::Cursor(cursor) => cursor
            .as_ref()
            .and_then(|cursor| input.insert("after".into(), cursor.as_str().into())),
    };
    input.insert("per_page".into(), query.per_page().into());
    input
}

/// `Collection` 的 JSON 转成一页记录；页码分页带总数，游标分页带下一页游标。
pub fn record_page(output: Value, key_field: &str) -> Result<RecordPage, RecordError> {
    let Value::Object(mut output) = output else {
        return Err(RecordError::permanent(
            "list procedure did not return a Collection",
        ));
    };
    let Some(Value::Array(rows)) = output.remove("data") else {
        return Err(RecordError::permanent(
            "list procedure did not return a Collection",
        ));
    };
    let records = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| Record::keyed(row, key_field, index));
    let mut page = RecordPage::new(records);
    let meta = output.remove("meta").unwrap_or(Value::Null);
    if let Some(total) = meta.get("total").and_then(Value::as_u64) {
        page = page.with_total(total);
    }
    if let Some(more) = meta.get("has_more").and_then(Value::as_bool) {
        let next = meta
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        page = page.with_more(more).with_cursors(None, next);
    }
    Ok(page)
}

/// 取数失败的四态：401 与 403 是拒绝，404 是空页，校验与冲突不重试，其余可重试。
/// 文案为空或框架固定英文时绑定内置 i18n 键（含带框架错误码如 `busy`/`timeout` 的情况），保留业务自定义文案不覆盖。
pub fn record_failure(error: LiveError) -> Result<RecordPage, RecordError> {
    let raw = error.message();
    match error.kind() {
        LiveErrorKind::Forbidden => {
            if raw.is_empty() || raw == DEFAULT_FORBIDDEN_MESSAGE {
                let message = builtin().message("sdui-record-error-forbidden");
                Err(RecordError::forbidden(message.text(&Language::default()))
                    .with_builtin_message(message))
            } else {
                Err(RecordError::forbidden(raw))
            }
        }
        LiveErrorKind::NotFound => Ok(RecordPage::new([])),
        LiveErrorKind::Invalid | LiveErrorKind::Conflict => Err(RecordError::permanent(raw)),
        LiveErrorKind::Unconfirmed => {
            if raw.is_empty() || raw == DEFAULT_UNCONFIRMED_MESSAGE {
                Err(RecordError::translated(
                    builtin().message("sdui-record-error-unconfirmed"),
                ))
            } else {
                Err(RecordError::new(raw))
            }
        }
        LiveErrorKind::Unavailable => {
            if raw.is_empty() || raw == UNAVAILABLE_MESSAGE {
                Err(RecordError::translated(
                    builtin().message("sdui-record-error-unavailable"),
                ))
            } else {
                Err(RecordError::new(raw))
            }
        }
        _ => Err(RecordError::new(raw)),
    }
}

/// 按名字调用列表 procedure 的数据源，身份固定为构造时的本页 viewer。
#[derive(Clone)]
pub struct ProcedureRecords {
    procedures: OwnedProcedures,
    name: &'static str,
    key_field: String,
    input: Map<String, Value>,
}

impl ProcedureRecords {
    pub fn new(procedures: OwnedProcedures, name: impl Into<&'static str>) -> Self {
        Self {
            procedures,
            name: name.into(),
            key_field: "id".into(),
            input: Map::new(),
        }
    }

    /// 记录里作为行 key 的字段，缺省 `id`。
    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    /// 表格查询之外的固定 input 键，例如 Fly 回收站的 `trashed`。
    pub fn with_input(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.input.insert(key.into(), value.into());
        self
    }
}

impl RecordSource for ProcedureRecords {
    fn load(
        &self,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, RecordError>> + Send {
        let mut input = list_input(query);
        input.extend(self.input.clone());
        async move {
            match self
                .procedures
                .procedures()
                .call(self.name, Value::Object(input))
                .await
            {
                Ok(output) => record_page(output, &self.key_field),
                Err(error) => record_failure(error),
            }
        }
    }
}

/// `TableState::new("orders", ctx.records(list_orders)?)`：在 `mount` 或 `event` 里取本页 viewer 的列表数据源。
pub trait ProcedureRecordsExt {
    fn records(&self, name: impl Into<&'static str>) -> LiveResult<SharedRecordSource>;
}

impl ProcedureRecordsExt for MountCtx<'_> {
    fn records(&self, name: impl Into<&'static str>) -> LiveResult<SharedRecordSource> {
        Ok(ProcedureRecords::new(self.procedures()?.owned(), name).into())
    }
}

impl ProcedureRecordsExt for EventCtx<'_> {
    fn records(&self, name: impl Into<&'static str>) -> LiveResult<SharedRecordSource> {
        Ok(ProcedureRecords::new(self.procedures()?.owned(), name).into())
    }
}
