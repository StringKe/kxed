//! 表单、表格与数据投影显式声明，避免数据库字段直接成为浏览器可读写的字段。

use super::action_slot;
use super::procedures::{
    self as slots, not_implemented, slot_write, ResourceProcedures, Unimplemented,
};
use super::{
    ActionTarget, EmbeddedRelation, ResourceAccess, ResourceAction, ResourceError, ResourceRoutes,
    SecretRevealStore,
};
use crate::sdui::infolist::Infolist;
use crate::sdui::schema::{Dehydrator, Schema, Validator};
use crate::sdui::table::{
    FilterTabs, PaginationMode, RecordPage, SharedRecordSource, Table, TableQuery, TableState,
};
use crate::sdui::{cell_text, Html, Link, MountReason, PageLanguage, SearchQuery, Viewer};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};
use std::{fmt::Display, future::Future, str::FromStr};

/// 数据操作取 `&self`，让自定义 service 持有数据库或 HTTP client；页面渲染不直接执行 I/O。实现方把数据操作写成 `async fn`；声明成 `impl Future + Send` 是为了页面的 mount 与 event future 可跨线程。
#[diagnostic::on_unimplemented(
    message = "`{Self}` 未实现 `ResourceContract`",
    label = "为 Fly 资源服务实现 `ResourceContract`（指定 `Record`、`Id`、`label()` 及 CRUD 方法）"
)]
pub trait ResourceContract: Send + Sync + 'static {
    /// 一条记录的领域类型。渲染面只认 `serde_json::Value`，默认的 `record_value` 经 `Serialize` 投影。
    type Record: Serialize + DeserializeOwned + Send + 'static;
    /// 记录身份。`Display` 用来拼 URL，`FromStr` 用来从路由参数取回。
    type Id: Clone + Send + Sync + Display + FromStr + 'static;
    /// 四条地址：列表、新建、详情、编辑。默认由 `plural_label` 规整成路径，`Articles` 得到 `/articles`；嵌套在父记录下的关联资源或要固定地址的资源自己实现。
    fn routes() -> ResourceRoutes {
        ResourceRoutes::new(super::routes::slug(&Self::plural_label()))
    }
    /// 单数的稳定名字：默认路由、日志与不翻译的界面用它，页面显示的资源名取 `localized_label`。
    fn label() -> String;
    /// 复数的稳定名字，默认路由由它规整。默认与单数相同：kxed 不做词形变化。
    fn plural_label() -> String {
        Self::label()
    }
    /// 页面上按 page 语言显示的单数标题，默认取 `label`。`label` 仍是默认路由与日志用的稳定名字，界面要翻译时只实现这一对方法；`page` 与其他取文案入口相同，写 `MESSAGES.text(page, key)`。
    fn localized_label(_page: &impl PageLanguage) -> String {
        Self::label()
    }
    /// 页面上按 page 语言显示的复数标题，用于列表页、导航与返回链接，默认取 `plural_label`。
    fn localized_plural_label(_page: &impl PageLanguage) -> String {
        Self::plural_label()
    }
    /// Panel 侧栏里列表条目的图标，例如一段内联 SVG；与 `DashboardContract::icon`、`Label::icon` 同名同义。缺省没有图标，桌面折叠侧栏后条目显示标题首字。
    fn icon() -> Option<Html> {
        None
    }
    /// 一条记录在详情与编辑页头里的称呼，例如 `Edit User 01` 里的 `User 01`；
    /// 默认依次回退记录里的 `name` / `title` / `label` / `key_field` 非空文本，均缺失时回退按 page 语言的 `localized_label`。
    fn record_label(record: &Value, page: &impl PageLanguage) -> String {
        for field in ["name", "title", "label", Self::key_field()] {
            let text = cell_text(record.get(field));
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        Self::localized_label(page)
    }
    /// 记录里承载身份的字段名。列表页按它拼行链接，因此必须与 `Self::Id` 的文本形式一致。
    fn key_field() -> &'static str {
        "id"
    }
    /// 乐观锁版本列在记录里的字段名，缺省 `None` 不检查。编辑页把 mount 时读到的版本留在服务端状态里，保存时写进 `update` 的 `data`，成功后重读记录取新版本；版本已变时 `update` 返回 [`ResourceError::version_conflict`]，表单保留已填内容。
    fn version_field() -> Option<&'static str> {
        None
    }
    /// 列表页的表格，默认 `form()` 的每个顶层字段一列文本。排序、筛选与表单外的列要自己实现；取数由 `records` 提供。
    fn table(state: &TableState) -> Table {
        Table::from_schema(state, Self::form())
    }
    /// 按资源实例构造列表页表格（如单租户模式隐藏租户列），默认委托 `table()`。
    fn table_for(&self, state: &TableState) -> Table {
        Self::table(state)
    }
    /// 列表页顶部筛选标签，支持角标计数、URL `?tab=` 同步与可选列集/附加筛选；缺省为空。
    fn filter_tabs(&self, _viewer: &Viewer) -> FilterTabs {
        FilterTabs::new()
    }
    /// 列表页分页模式，缺省 `Standard`；千万级大表可设为 `Simple` 跳过 `COUNT(*)`。
    fn pagination_mode() -> PaginationMode {
        PaginationMode::Standard
    }
    /// 列表每行操作列里的导航链接，排在 Record 动作之前，与动作及删除共用每行平铺 3 个控件的上限，超出部分收进「More」；求值根是整条记录，用 `Link::visible` 按行控制显隐。
    fn row_links() -> Vec<Link> {
        Vec::new()
    }
    /// 只读列表页是否在行尾独立保留「查看」入口列；缺省 `false`（由记录链接进入详情）。
    fn show_view_row_action() -> bool {
        false
    }
    /// 关联页面与普通列表共用查询默认值，URL 仍可覆盖分页、排序和筛选。
    fn table_defaults() -> TableQuery {
        TableQuery::new()
    }
    /// 列表首次使用空态的标题，例如死信页的「没有死信」；缺省 `None` 用 Fly 的通用文案。
    fn empty_heading(_page: &impl PageLanguage) -> Option<String> {
        None
    }
    /// 首次使用空态的说明，返回 `Some` 时有无新建权限都用它；缺省 `None` 按新建权限取 Fly 的通用说明。
    fn empty_description(_page: &impl PageLanguage) -> Option<String> {
        None
    }
    /// 树形列表：返回指向父记录的字段名时，列表按 parent_id 关系渲染成树形表格，只对根行分页，展开时经 `RecordSource::children` 懒加载子行。`records` 返回的数据源负责按 `TableQuery::tree_parent` 只取根行并实现 `children`，子行同样必须应用 viewer 的租户与行级条件。
    fn tree_parent() -> Option<&'static str> {
        None
    }
    /// 新建与编辑共用的表单。要按操作分叉时读 `ClosureCtx::operation`，或分别覆盖 `create_form` / `edit_form`。
    fn form() -> Schema;
    fn create_form(&self) -> Schema {
        Self::form()
    }
    fn edit_form(&self) -> Schema {
        Self::form()
    }
    /// 详情页下方的内嵌关联子表 Tab，默认空；`Panel::resource::<R>()` 构造 `ViewPage` 时自动挂载。
    fn embedded_relations(&self) -> Vec<EmbeddedRelation<Self::Id>> {
        Vec::new()
    }
    /// 详情页的只读视图，求值根是这条记录。默认把 `form()` 的每个顶层字段列成一条文本 entry。
    fn infolist(record: &Value) -> Infolist {
        Infolist::from_schema(record.clone(), Self::form())
    }
    /// 详情页正文，求值根是这条记录。默认就是 `infolist()` 一张卡；内容分几块时返回由多个 `Section` 组成的 `Schema`，每块一张卡片。
    fn detail(record: &Value) -> Schema {
        Schema::new().component(Self::infolist(record))
    }
    /// 保存前的服务端校验，默认按 `form()` 派生：字段规则在服务端执行，不可见字段不校验。增减字段写成 `Validator::from_schema(Self::form()).field(&extra).without("name")`。
    fn validator() -> Validator {
        Validator::from_schema(Self::form())
    }
    /// 新建页保存前的实例级服务端校验，默认从 `self.create_form()` 派生。
    fn create_validator(&self) -> Validator {
        Validator::from_schema(self.create_form())
    }
    /// 编辑页保存前的实例级服务端校验，默认从 `self.edit_form()` 派生。
    fn edit_validator(&self) -> Validator {
        Validator::from_schema(self.edit_form())
    }
    /// 提交面转换，默认按 `form()` 派生：disabled 与不可见字段不进提交面，表单外的键一律丢弃，`create` 与 `update` 只收到表单字段。增减字段的写法同 `validator`。
    fn dehydrator() -> Dehydrator {
        Dehydrator::from_schema(Self::form())
    }
    /// 新建页提交面转换，默认从 `self.create_form()` 派生。
    fn create_dehydrator(&self) -> Dehydrator {
        Dehydrator::from_schema(self.create_form())
    }
    /// 编辑页提交面转换，默认从 `self.edit_form()` 派生。
    fn edit_dehydrator(&self) -> Dehydrator {
        Dehydrator::from_schema(self.edit_form())
    }
    /// 编辑页回显与刷新用的记录投影：默认合并 `record_value(record)` 与 `self.edit_form()` 声明的字段，
    /// 保证覆写 `edit_form(&self)` 新增的字段在编辑页加载与保存后刷新时都能正确回显。
    fn edit_record_value(&self, record: &Self::Record) -> Value {
        let mut projected = Self::record_value(record);
        let raw = serde_json::to_value(record).unwrap_or_else(|error| {
            panic!("{} record cannot be serialized: {error}", Self::label())
        });
        if let (Value::Object(dst), Value::Object(extra)) =
            (&mut projected, self.edit_form().project(&raw))
        {
            for (key, value) in extra {
                dst.entry(key).or_insert(value);
            }
        }
        projected
    }
    /// 详情与编辑表单读的记录投影，默认保留 `key_field`、`version_field`、`form()` 的顶层字段以及 `infolist()` 引用的字段，未声明的敏感列不进 store。序列化失败是实现错误。
    fn record_value(record: &Self::Record) -> Value {
        let value = serde_json::to_value(record).unwrap_or_else(|error| {
            panic!("{} record cannot be serialized: {error}", Self::label())
        });
        let mut projected = Self::form().project(&value);
        for name in Self::infolist(&value).entry_names() {
            if let Some(carried) = crate::sdui::schema::dehydrate::get_path(&value, name) {
                crate::sdui::schema::dehydrate::set_path(&mut projected, name, carried.clone());
            }
        }
        if let Value::Object(fields) = &mut projected {
            for name in std::iter::once(Self::key_field()).chain(Self::version_field()) {
                if let Some(carried) = value.get(name) {
                    fields.insert(name.to_owned(), carried.clone());
                }
            }
        }
        projected
    }
    /// 详情页加载记录时的异步投影钩子，默认委托 `record_value`；需要异步查表翻译外键雪花 ID 等只读展示字段时覆盖此方法。
    fn view_record_value(
        &self,
        _viewer: &Viewer,
        record: &Self::Record,
    ) -> impl Future<Output = Value> + Send {
        let projected = Self::record_value(record);
        async move { projected }
    }
    /// 一条记录的身份；默认取 `record_value` 里 `key_field` 的文本再按 `FromStr` 解析，`key_field` 必须与 `Self::Id` 的文本形式一致。
    fn record_id(record: &Self::Record) -> Self::Id {
        let value = Self::record_value(record);
        let text = cell_text(value.get(Self::key_field()));
        text.parse().unwrap_or_else(|_| {
            panic!(
                "{} record field `{}` is not a valid id: {text:?}",
                Self::label(),
                Self::key_field()
            )
        })
    }
    /// 新建表单的初始值。它必须是纯函数：重挂会再执行一次。不是表单字段的键不会进入提交面。
    fn blank_form(&self) -> Value {
        Value::Object(Map::new())
    }
    /// 按当前 viewer 生成新建表单初始值，默认委托 `blank_form()`。
    fn blank_form_for(&self, _viewer: &Viewer) -> Value {
        self.blank_form()
    }
    /// 数据方法与动作改由 procedure 提供时返回槽位；同一个 Resource 要么返回槽位，要么手写，不混用。
    fn procedures() -> Option<ResourceProcedures> {
        None
    }

    /// 资源是否支持新建记录。使用 procedure 槽位时默认按 `procedures.create.is_some()` 判定，否则默认 `true`。
    fn supports_create(&self) -> bool {
        Self::procedures().is_none_or(|procedures| procedures.create.is_some())
    }

    /// 资源是否支持删除记录。使用 procedure 槽位时默认按 `procedures.delete.is_some()` 判定，否则默认 `true`。
    fn supports_delete(&self) -> bool {
        Self::procedures().is_none_or(|procedures| procedures.delete.is_some())
    }

    /// 每次加载和事件重新读取权限；不能把角色或租户归属从浏览器字段中取回。缺省从槽位的 `admit` 派生，没有槽位时拒绝并写 warn。
    fn access(
        &self,
        _viewer: &Viewer,
        id: Option<&Self::Id>,
    ) -> impl Future<Output = Result<ResourceAccess, ResourceError>> + Send {
        let id = id.map(ToString::to_string);
        async move {
            match Self::procedures() {
                Some(procedures) => slots::access::<Self>(procedures, id).await,
                None => Err(not_implemented(&Self::label(), "access", None)),
            }
        }
    }

    /// 列表一页的取数，必须将 viewer 的租户与行级条件应用于查询及总数统计；平铺列表只实现这一个方法即可。
    fn list(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, ResourceError>> + Send {
        async move { Ok(self.records(viewer).load(query).await?) }
    }

    /// 树形子行与展开行的数据源，条件要求同 `list`；实现了它而没实现 `list` 时，列表页也从它取数，两者都不实现时列表页报错。
    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        match Self::procedures().and_then(|procedures| procedures.list) {
            Some(name) => slots::records::<Self>(name, false),
            None => SharedRecordSource::new(Unimplemented(Self::label())),
        }
    }

    fn find(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
    ) -> impl Future<Output = Result<Self::Record, ResourceError>> + Send {
        let input = slots::id_input(id);
        async move {
            let Some(name) = Self::procedures().and_then(|procedures| procedures.find) else {
                return Err(not_implemented(&Self::label(), "find", None));
            };
            slots::decode::<Self, _>(slots::call(name, input).await?, "find")
        }
    }

    /// 是否参与 `Panel::with_global_search`。顶栏搜索框的占位文字据此列出能搜的范围；覆盖 `global_search` 的 Resource 同时覆盖它并返回 `true`。
    fn has_global_search() -> bool {
        Self::procedures().is_some_and(|procedures| procedures.search.is_some())
    }
    /// `Panel::with_global_search` 顶栏搜索取数：在 `access(viewer, None)` 放行 `List` 后调用，按 `query.term()` 返回至多 `query.limit()` 条记录（租户与行级条件同 `list`），每条再经 `access` 核对 `View`；缺省 `Ok(None)` 不参与搜索。
    fn global_search(
        &self,
        _viewer: &Viewer,
        query: &SearchQuery,
    ) -> impl Future<Output = Result<Option<Vec<Self::Record>>, ResourceError>> + Send {
        let input = serde_json::json!({"search": query.term(), "per_page": query.limit().min(100)});
        async move {
            let Some(name) = Self::procedures().and_then(|procedures| procedures.search) else {
                return Ok(None);
            };
            let output = slots::call(name, input).await?;
            let rows = output
                .get("data")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            Ok(Some(slots::decode::<Self, _>(rows, "search")?))
        }
    }

    /// 只读 Resource 的 `access` 不放行写入，无需实现三个写操作；若 `access` 放行却未实现，页面提示操作未开放并记录 warn 日志。
    fn create(
        &self,
        _viewer: &Viewer,
        data: &Value,
    ) -> impl Future<Output = Result<Self::Id, ResourceError>> + Send {
        let input = data.clone();
        async move {
            let Some(name) = Self::procedures().and_then(|procedures| procedures.create) else {
                return Err(not_implemented(&Self::label(), "create", None));
            };
            slots::created_id::<Self>(&slots::call(name, input).await?)
        }
    }

    /// 写入本身必须包含租户与行级条件，先查权限不能替代写入时的条件。
    fn update(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        let input = slots::with_id(data, id);
        slot_write::<Self>(|procedures| procedures.update, "update", input)
    }

    fn delete(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        slot_write::<Self>(|p| p.delete, "delete", slots::id_input(id))
    }
    /// 回收站的一页：已软删除的记录，租户与行级条件同 `list`。`access(viewer, None)` 放行 `Restore` 时列表页顶部才有「回收站」切换。
    fn list_deleted(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> impl Future<Output = Result<RecordPage, ResourceError>> + Send {
        let slot = Self::procedures().and_then(|procedures| procedures.list_deleted);
        let source = slot.map(|name| slots::records::<Self>(name, true));
        async move {
            match source {
                Some(source) => Ok(source.load(query).await?),
                None => Err(not_implemented(&Self::label(), "list_deleted", None)),
            }
        }
    }
    /// 恢复一条已删除的记录。回收站每行经 `access(viewer, Some(id))` 裁决，放行 `Restore` 的行才能恢复，`access` 因此要能对已删除的 id 作答；写入本身仍须带租户与行级条件。`SeaOrmStore::restore` 是现成实现。
    fn restore(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        slot_write::<Self>(|p| p.restore, "restore", slots::id_input(id))
    }
    fn actions() -> Vec<ResourceAction> {
        Vec::new()
    }

    /// 缺省从动作槽位的 `admit` 派生，没有槽位时拒绝；批量动作在任何写入前逐条重新检查。
    fn authorize_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        id: Option<&Self::Id>,
    ) -> impl Future<Output = Result<bool, ResourceError>> + Send {
        let id = id.map(ToString::to_string);
        async move {
            match Self::procedures().and_then(|procedures| procedures.actions) {
                Some(name) => action_slot::allowed(name, id).await,
                None => Ok(false),
            }
        }
    }

    /// 缺省调用动作槽位，input 是 `{ action, id }` 或 `{ action, ids, data }`；没有槽位时是「这项操作还没有开放」。
    fn run_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        data: &Value,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        let action = action.to_owned();
        let (id, ids) = action_slot::target(target);
        let data = data.clone();
        async move {
            match Self::procedures().and_then(|procedures| procedures.actions) {
                Some(name) => action_slot::run(name, action, id, ids, data).await,
                None => Err(not_implemented(&Self::label(), "run_action", Some(&action))),
            }
        }
    }

    /// 表单页每次 mount 之后调用一次，返回值就是最终初始值。占号、写草稿、发通知这类一次性副作用只在 `reason` 为 `MountReason::Initial` 时执行：`Navigate` 是 SPA 换页，`Remount` 是换进程重建。
    fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        form: Value,
    ) -> impl Future<Output = Result<Value, ResourceError>> + Send {
        async move { Ok(form) }
    }
    /// 绑定当前操作者会话的一次性密文回显存储；`create` 或 `run_action` 写入后由页面首次渲染时原子取出并销毁。
    fn secret_reveal(&self) -> Option<&SecretRevealStore> {
        None
    }
}
