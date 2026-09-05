//! Resource 契约。Filament 指着 Eloquent 模型自动出 CRUD，kxed 没有 migration、
//! 没有运行时 schema 反射，组件树也不执行 SQL，因此表格、表单、详情与五个数据操作
//! 全部显式声明；框架不从任何模型元数据里推断它们。

use super::{ResourceError, ResourceRoutes};
use crate::infolist::Infolist;
use crate::schema::{Dehydrator, Schema, Validator};
use crate::table::{RecordSource, Table, TableState};
use crate::{ComponentFuture, MountReason};
use serde_json::{Map, Value};
use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;

/// 数据操作返回的 future。只在 `mount` 与 event handler 里被 await，render 保持同步。
pub type ResourceFuture<'a, T> = ComponentFuture<'a, Result<T, ResourceError>>;

/// 一个资源的完整契约：四个页面骨架据此组装出列表、新建、编辑与详情。形状方法是关联函数，
/// 因为 UI 不依赖数据句柄；数据操作取 `&self`，实现方把 `DatabaseConnection`、HTTP client
/// 或内存集合放进自己的类型里。module 文档列出的四件事不做，需要时写成普通字段与 handler。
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

    /// 列表页的数据源。查询模型是既有的 `TableQuery`，分页、排序、搜索与筛选都在里面。
    fn records(&self) -> Arc<dyn RecordSource>;

    fn find<'a>(&'a self, id: &'a Self::Id) -> ResourceFuture<'a, Self::Record>;

    fn create<'a>(&'a self, data: &'a Value) -> ResourceFuture<'a, Self::Id>;

    fn update<'a>(&'a self, id: &'a Self::Id, data: &'a Value) -> ResourceFuture<'a, ()>;

    fn delete<'a>(&'a self, id: &'a Self::Id) -> ResourceFuture<'a, ()>;

    /// 表单页每次 mount 之后调用一次，`form` 是初始值，返回值就是最终初始值。占号、写草稿、
    /// 发通知这类一次性副作用只在 `reason` 为 `MountReason::Initial` 时执行：`Navigate` 是
    /// SPA 换页，`Remount` 是换进程重建，重复执行会写出第二份草稿、第二个占号与第二条通知。
    fn mount_form(&self, _reason: MountReason, form: Value) -> ResourceFuture<'_, Value> {
        Box::pin(async move { Ok(form) })
    }
}
