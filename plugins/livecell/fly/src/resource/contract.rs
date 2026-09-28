//! 表单、表格与数据投影显式声明，避免数据库字段直接成为浏览器可读写的字段。

use super::{ActionTarget, ResourceAccess, ResourceAction, ResourceError, ResourceRoutes};
use kxed_livecell_sdui::infolist::Infolist;
use kxed_livecell_sdui::schema::{Dehydrator, Schema, Validator};
use kxed_livecell_sdui::table::{RecordSource, Table, TableQuery, TableState};
use kxed_livecell_sdui::{ComponentFuture, MountReason, Viewer};
use serde_json::{Map, Value};
use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;

/// 数据操作返回的 future。只在 `mount` 与 event handler 里被 await，render 保持同步。
pub type ResourceFuture<'a, T> = ComponentFuture<'a, Result<T, ResourceError>>;

/// 数据操作取 `&self`，让自定义 service 持有数据库或 HTTP client；页面渲染不直接执行 I/O。
pub trait ResourceContract: Send + Sync + 'static {
    /// 一条记录的领域类型。渲染面只认 `serde_json::Value`，转换由 `record_value` 显式给出。
    type Record: Send + 'static;

    /// 记录身份。`Display` 用来拼 URL，`FromStr` 用来从路由参数取回。
    type Id: Clone + Send + Sync + Display + FromStr + 'static;

    /// 四条地址：列表、新建、详情、编辑。
    fn routes() -> ResourceRoutes;

    /// 单数标题，用于新建、编辑与详情页的标题。
    fn label() -> String;

    /// 复数标题，用于列表页。默认与单数相同：kxed 不做词形变化。
    fn plural_label() -> String {
        Self::label()
    }

    /// 一条记录在标题里的称呼，例如 `Edit User 01` 里的 `User 01`。
    fn record_label(_record: &Value) -> String {
        Self::label()
    }

    /// 记录里承载身份的字段名。列表页按它拼行链接，因此必须与 `Self::Id` 的文本形式一致。
    fn key_field() -> &'static str {
        "id"
    }

    /// 列表页的表格。列、筛选、批量动作都写在这里；取数由 `records` 提供。
    fn table(state: &TableState) -> Table;

    /// 关联页面与普通列表共用查询默认值，URL 仍可覆盖分页、排序和筛选。
    fn table_defaults() -> TableQuery {
        TableQuery::new()
    }

    /// 树形列表：返回指向父记录的字段名时，列表按 parent_id 关系渲染成树形表格，只对根行分页，
    /// 展开时经 `RecordSource::children` 懒加载子行。`records` 返回的数据源负责按 `TableQuery::tree_parent`
    /// 只取根行并实现 `children`，子行同样必须应用 viewer 的租户与行级条件。
    fn tree_parent() -> Option<&'static str> {
        None
    }

    /// 新建与编辑共用的表单。要按操作分叉时读 `ClosureCtx::operation`。
    fn form() -> Schema;

    /// 详情页的只读视图，求值根是这条记录。
    fn infolist(record: &Value) -> Infolist;

    /// 保存前的服务端校验。默认空校验器等于不校验，声明了规则的字段必须列进来，
    /// 否则浏览器约束属性是唯一防线。
    fn validator() -> Validator {
        Validator::new()
    }

    /// 提交面转换。默认不改写任何字段，因此 disabled 字段也会原样进入 `create` 与 `update`；
    /// 表单里有 disabled 或需要归一的字段时必须列进来。
    fn dehydrator() -> Dehydrator {
        Dehydrator::new()
    }

    /// 一条记录的渲染面。表格、详情与编辑表单都读它。
    fn record_value(record: &Self::Record) -> Value;

    /// 一条记录的身份。`create` 之后的跳转与 `update` 都用它。
    fn record_id(record: &Self::Record) -> Self::Id;

    /// 新建表单的初始值。它必须是纯函数：重挂会再执行一次。
    fn blank_form(&self) -> Value {
        Value::Object(Map::new())
    }

    /// 每次加载和事件重新读取权限；不能把角色或租户归属从浏览器字段中取回。
    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: Option<&'a Self::Id>,
    ) -> ResourceFuture<'a, ResourceAccess>;

    /// 数据源必须将 viewer 的租户与行级条件应用于查询及总数统计。
    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource>;

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a Self::Id)
        -> ResourceFuture<'a, Self::Record>;

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, Self::Id>;

    /// 写入本身必须包含租户与行级条件，先查权限不能替代写入时的条件。
    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a Self::Id,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()>;

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a Self::Id) -> ResourceFuture<'a, ()>;

    fn actions() -> Vec<ResourceAction> {
        Vec::new()
    }

    /// 默认拒绝；批量动作在任何写入前逐条重新检查，不能用按钮可见性替代权限。
    fn authorize_action<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _action: &'a str,
        _id: Option<&'a Self::Id>,
    ) -> ResourceFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    /// 批量 service 自行控制事务；每次写入仍需带租户、行级条件及业务幂等条件。
    fn run_action<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _action: &'a str,
        _target: &'a ActionTarget<Self::Id>,
        _data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async { Err(ResourceError::denied("This action is not allowed")) })
    }

    /// 表单页每次 mount 之后调用一次，`form` 是初始值，返回值就是最终初始值。占号、写草稿、
    /// 发通知这类一次性副作用只在 `reason` 为 `MountReason::Initial` 时执行：`Navigate` 是
    /// SPA 换页，`Remount` 是换进程重建，重复执行会写出第二份草稿、第二个占号与第二条通知。
    fn mount_form<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _reason: MountReason,
        form: Value,
    ) -> ResourceFuture<'a, Value> {
        Box::pin(async move { Ok(form) })
    }
}
