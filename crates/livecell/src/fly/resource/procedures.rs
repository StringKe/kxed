//! Resource 的数据方法与自定义动作支持由 procedure 提供：`ResourceContract::procedures` 返回槽位后，缺省的 `access`、`records`、`find`、`create`、`update`、`delete`、`list_deleted`、`restore`、`global_search`、`authorize_action` 与 `run_action` 按名字调用对应 procedure，身份是本页 viewer。
//! 同一个 Resource 要么返回槽位，要么手写这些方法，不混用：手写的方法优先，槽位被覆盖。

use super::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::table::{RecordError, RecordPage, RecordSource, TableQuery};
use crate::sdui::{
    current_procedures, LiveError, OwnedProcedures, ProcedureRecords, ProcedureUsage,
    SharedRecordSource,
};
use serde_json::{json, Map, Value};

pub(crate) async fn slot_write<R: ResourceContract + ?Sized>(
    slot: fn(ResourceProcedures) -> Option<&'static str>,
    operation: &'static str,
    input: Value,
) -> Result<(), ResourceError> {
    match R::procedures().and_then(slot) {
        Some(name) => call(name, input).await.map(drop),
        None => Err(not_implemented(&R::label(), operation, None)),
    }
}

pub(crate) fn not_implemented(
    resource: &str,
    operation: &'static str,
    action: Option<&str>,
) -> ResourceError {
    tracing::warn!(target: "kxed::livecell", resource, operation, action, "the Resource access allows this write but the Resource does not implement it");
    ResourceError::builtin(ResourceErrorKind::Failed, "fly-operation-not-implemented")
}

pub(crate) struct Unimplemented(pub(crate) String);

impl RecordSource for Unimplemented {
    async fn load(&self, _query: &TableQuery) -> Result<RecordPage, RecordError> {
        Err(RecordError::new(format!(
            "{} implements neither ResourceContract::list nor records",
            self.0
        )))
    }
}

/// 槽位里的名字由 `#[query]`、`#[mutation]` 生成的同名单元结构给出。
#[derive(Clone, Debug, Default)]
pub struct ResourceProcedures {
    pub(crate) access: Option<&'static str>,
    pub(crate) list: Option<&'static str>,
    pub(crate) find: Option<&'static str>,
    pub(crate) create: Option<&'static str>,
    pub(crate) update: Option<&'static str>,
    pub(crate) patch: Option<&'static str>,
    pub(crate) delete: Option<&'static str>,
    pub(crate) list_deleted: Option<&'static str>,
    pub(crate) restore: Option<&'static str>,
    pub(crate) reorder: Option<&'static str>,
    pub(crate) search: Option<&'static str>,
    pub(crate) actions: Option<&'static str>,
    pub(crate) inline_actions: Vec<(&'static str, &'static str)>,
    pub(crate) sortable: Option<&'static [&'static str]>,
}

impl ResourceProcedures {
    pub fn new() -> Self {
        Self::default()
    }

    /// 权限清单 query：input 是 `{ id }`，输出调用者能做的操作名数组（`list`、`view`、`create`、`update`、`delete`、`restore`）。
    /// 给了它，`access` 只调这一个 query，不再按各操作槽位的 `admit` 派生；需要运行时角色或额外条件时用它。
    pub fn access(mut self, procedure: impl Into<&'static str>) -> Self {
        self.access = Some(procedure.into());
        self
    }

    /// 列表 query：input 是 `ListInput`，输出 `Collection`。
    pub fn list(mut self, procedure: impl Into<&'static str>) -> Self {
        self.list = Some(procedure.into());
        self
    }

    /// 按 `id` 取一条记录，输出反序列化成 `ResourceContract::Record`。
    pub fn find(mut self, procedure: impl Into<&'static str>) -> Self {
        self.find = Some(procedure.into());
        self
    }

    /// input 是表单的脱水结果，输出是新记录的 id 或带 `id` 字段的记录。
    pub fn create(mut self, procedure: impl Into<&'static str>) -> Self {
        self.create = Some(procedure.into());
        self
    }

    /// input 是表单的脱水结果加上 `id`。
    pub fn update(mut self, procedure: impl Into<&'static str>) -> Self {
        self.update = Some(procedure.into());
        self
    }

    /// 行内单字段补丁更新：input 是被改字段（及可选乐观锁版本）加上 `id`。
    pub fn patch(mut self, procedure: impl Into<&'static str>) -> Self {
        self.patch = Some(procedure.into());
        self
    }

    pub fn delete(mut self, procedure: impl Into<&'static str>) -> Self {
        self.delete = Some(procedure.into());
        self
    }

    /// 回收站：`list` 收到带 `trashed: true` 的 `ListInput`，可以与列表槽是同一个 query；`restore` 按 `id` 恢复。
    pub fn trash(
        mut self,
        list: impl Into<&'static str>,
        restore: impl Into<&'static str>,
    ) -> Self {
        self.list_deleted = Some(list.into());
        self.restore = Some(restore.into());
        self
    }

    /// 拖拽重排：input 是 `{ ids: [...] }`，表示排序后的本页主键列表。
    pub fn reorder(mut self, procedure: impl Into<&'static str>) -> Self {
        self.reorder = Some(procedure.into());
        self
    }

    /// 顶栏搜索：input 是只带 `search` 与 `per_page` 的 `ListInput`。
    pub fn search(mut self, procedure: impl Into<&'static str>) -> Self {
        self.search = Some(procedure.into());
        self
    }

    /// 自定义动作：一个 procedure 处理这个 Resource 的全部动作，input 是 `{ action, id }` 或 `{ action, ids, data }`。
    pub fn actions(mut self, procedure: impl Into<&'static str>) -> Self {
        self.actions = Some(procedure.into());
        self
    }

    /// 为指定列绑定行内编辑专用 procedure；后声明的同名列覆盖前者。
    pub fn inline_action(
        mut self,
        column: &'static str,
        procedure: impl Into<&'static str>,
    ) -> Self {
        let procedure = procedure.into();
        self.inline_actions
            .retain(|(existing, _)| *existing != column);
        self.inline_actions.push((column, procedure));
        self
    }

    /// 列表 query 的 `ListSpec` 允许排序的列，传 `SPEC.sortable()`。写了它，表格里声明为可排序的列必须都在清单里，`Panel::resource` 注册时核对。
    pub fn sortable(mut self, columns: &'static [&'static str]) -> Self {
        self.sortable = Some(columns);
        self
    }

    pub const fn patch_procedure(&self) -> Option<&'static str> {
        self.patch
    }

    pub const fn reorder_procedure(&self) -> Option<&'static str> {
        self.reorder
    }

    pub fn inline_action_procedure(&self, column: &str) -> Option<&'static str> {
        self.inline_actions
            .iter()
            .find(|(name, _)| *name == column)
            .map(|&(_, procedure)| procedure)
    }

    pub fn inline_actions(&self) -> &[(&'static str, &'static str)] {
        &self.inline_actions
    }

    /// 每个槽位的名字与用途，注册时交给 runtime 核对。
    pub(crate) fn uses(&self) -> Vec<(&'static str, ProcedureUsage)> {
        let reads = [self.access, self.list, self.list_deleted, self.search]
            .into_iter()
            .flatten()
            .map(|name| (name, ProcedureUsage::List));
        let writes = [
            self.create,
            self.update,
            self.patch,
            self.delete,
            self.restore,
            self.reorder,
        ]
        .into_iter()
        .flatten()
        .chain(self.inline_actions.iter().map(|&(_, name)| name))
        .map(|name| (name, ProcedureUsage::Write));
        let finds = self.find.map(|name| (name, ProcedureUsage::Find));
        reads.chain(writes).chain(finds).collect()
    }
}

/// 表格声明的可排序列不在 `ListSpec` 清单里时，点那一列排序就是 422，注册时说出来。
pub(crate) fn unsortable<R: ResourceContract + ?Sized>() -> Option<String> {
    let listed = R::procedures()?.sortable?;
    let state = crate::sdui::table::TableState::preloaded(
        "check",
        crate::sdui::table::RecordPage::new(Vec::new()),
    );
    let capabilities = R::table(&state).capabilities();
    let extra: Vec<&str> = capabilities
        .sortable_columns()
        .filter(|column| !listed.contains(column))
        .collect();
    (!extra.is_empty()).then(|| {
        format!(
            "Resource {} declares sortable columns {extra:?} that its ListSpec does not list ({listed:?})",
            R::label()
        )
    })
}

pub(crate) fn page() -> Result<OwnedProcedures, ResourceError> {
    current_procedures().ok_or_else(|| LiveError::unavailable("Resource procedures run only inside a Livecell page callback after LivecellPlugin starts").into())
}

pub(crate) fn records<R: ResourceContract + ?Sized>(
    name: &'static str,
    trashed: bool,
) -> SharedRecordSource {
    match current_procedures() {
        Some(procedures) => {
            let records = ProcedureRecords::new(procedures, name).key_field(R::key_field());
            match trashed {
                true => records.with_input("trashed", true).into(),
                false => records.into(),
            }
        }
        None => SharedRecordSource::new(Unimplemented(R::label())),
    }
}

pub(crate) async fn call(name: &'static str, input: Value) -> Result<Value, ResourceError> {
    Ok(page()?.procedures().call(name, input).await?)
}

pub(crate) fn id_input(id: &impl std::fmt::Display) -> Value {
    json!({ "id": id.to_string() })
}

pub(crate) fn with_id(data: &Value, id: &impl std::fmt::Display) -> Value {
    let mut input = data.as_object().cloned().unwrap_or_else(Map::new);
    input.insert("id".into(), id.to_string().into());
    Value::Object(input)
}

/// create 的输出是 id 本身或带 `id` 字段的记录。
pub(crate) fn created_id<R: ResourceContract + ?Sized>(
    output: &Value,
) -> Result<R::Id, ResourceError> {
    let id = output.get("id").unwrap_or(output);
    let text = match id {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return Err(malformed::<R>("create")),
    };
    text.parse().map_err(|_| malformed::<R>("create"))
}

pub(crate) fn decode<R: ResourceContract + ?Sized, T: serde::de::DeserializeOwned>(
    output: Value,
    slot: &'static str,
) -> Result<T, ResourceError> {
    serde_json::from_value(output).map_err(|_| malformed::<R>(slot))
}

pub(crate) fn malformed<R: ResourceContract + ?Sized>(slot: &'static str) -> ResourceError {
    tracing::warn!(target: "kxed::livecell", resource = R::label(), slot, "the Resource procedure returned a value of the wrong shape");
    ResourceError::builtin(ResourceErrorKind::Failed, "fly-operation-not-implemented")
}

pub(crate) use super::access_slot::{access, prefetch, with_prefetch};
