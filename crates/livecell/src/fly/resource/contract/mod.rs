//! 表单、表格与数据投影显式声明，避免数据库字段直接成为浏览器可读写的字段。
mod defaults;
mod projection;
use super::procedures::{self as slots, slot_write, ResourceProcedures};
use super::{
    ActionTarget, EmbeddedRelation, RecordHeading, ResourceAccess, ResourceAction, ResourceError,
    ResourceFeedbackStore, ResourceRoutes, SecretRevealStore,
};
use crate::hooks::{RenderHookCtx, ResourceHook};
use crate::sdui::table::{FilterTabs, PaginationMode};
use crate::sdui::{
    Dehydrator, FieldChange, FormChangeCtx, Infolist, Link, MountReason, PageLanguage, PreEscaped,
    RecordPage, RenderSink, Schema, SearchQuery, SharedRecordSource, Table, TableQuery, TableState,
    Validator, Viewer,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};
use std::{fmt::Display, future::Future, str::FromStr};

/// `ResourceContract` 异步方法的返回约束：可跨线程、产出 `Result<T, ResourceError>` 的 future，实现方照常写 `async fn`。
pub trait ResourceReply<T>: Future<Output = Result<T, ResourceError>> + Send {}
impl<T, F: Future<Output = Result<T, ResourceError>> + Send> ResourceReply<T> for F {}

/// 数据操作取 `&self`，让自定义 service 持有数据库或 HTTP client；页面渲染不直接执行 I/O。实现方把数据操作写成 `async fn`；声明成 `impl ResourceReply` 是为了页面的 mount 与 event future 可跨线程。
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
    /// 页面上按 page 语言显示的单数标题，默认取 `label`。`label` 仍是默认路由与日志用的稳定名字，界面要翻译时只实现这一对方法。
    fn localized_label(_page: &impl PageLanguage) -> String {
        Self::label()
    }
    /// 页面上按 page 语言显示的复数标题，用于列表页、导航与返回链接，默认取 `plural_label`。
    fn localized_plural_label(_page: &impl PageLanguage) -> String {
        Self::plural_label()
    }
    /// Panel 侧栏里列表条目的图标，例如一段内联 SVG；缺省没有图标，桌面折叠侧栏后条目显示标题首字。
    fn icon() -> Option<PreEscaped<String>> {
        None
    }
    /// 一条记录在详情与编辑页头里的称呼，例如 `Edit User 01` 里的 `User 01`；默认依次回退记录里的 `name` / `title` / `label` / `key_field` 非空文本，均缺失时回退按 page 语言的 `localized_label`。
    fn record_label(record: &Value, page: &impl PageLanguage) -> String {
        projection::default_record_label::<Self>(record, page)
    }
    /// 详情页标题旁的状态徽标与标题下的副标题，取自这条记录；缺省两者都没有。
    fn record_heading(_record: &Value, _page: &impl PageLanguage) -> RecordHeading {
        RecordHeading::default()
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
    /// 列表页顶部筛选标签，可按 viewer 异步生成，缺省为空；标签不是权限边界，可见范围仍须在 `list` 里按 viewer 过滤。
    fn filter_tabs(&self, _viewer: &Viewer) -> impl ResourceReply<FilterTabs> {
        async { Ok(FilterTabs::new()) }
    }
    /// 列表顶部有没有筛选标签，只影响点进列表时的占位：`filter_tabs` 要按 viewer 取数，占位出现在取数之前。实现了 `filter_tabs` 就返回 `true`。
    fn has_filter_tabs() -> bool {
        false
    }
    /// `header_summary` 会给出几张统计卡片，只影响点进列表时的占位，理由同 `has_filter_tabs`；缺省 0，占位不画卡片。
    fn header_stat_count() -> usize {
        0
    }
    /// 列表页分页模式，缺省 `Standard`；千万级大表可设为 `Simple` 跳过 `COUNT(*)`。
    fn pagination_mode() -> PaginationMode {
        PaginationMode::Standard
    }
    /// 列表每行操作列里的导航链接，排在 Record 动作之前，与动作及删除共用 `row_inline_limit` 个平铺名额，超出部分收进「More」；求值根是整条记录，用 `Link::visible` 按行控制显隐。
    fn row_links() -> Vec<Link> {
        Vec::new()
    }
    /// 列表行尾是否放「查看」；缺省 `false`，整行点击已进入详情。
    fn should_show_view_row_action() -> bool {
        false
    }
    /// 列表每行最多平铺几个操作，「More」触发键不计入。编辑、Record 动作与删除依次排列，全部放得下才都平铺，否则平铺前几个、其余收进「More」。
    fn row_inline_limit() -> usize {
        2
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
    /// 树形列表：返回指向父记录的字段名时，列表按 parent_id 关系渲染成树形表格，只对根行分页，展开时经 `RecordSource::children` 懒加载子行。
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
    fn render_hook(&self, _: ResourceHook, _: &RenderHookCtx<'_>, _: &mut RenderSink<'_>) {}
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
    /// 编辑页回显与刷新用的记录投影：默认合并 `record_value(record)` 与 `self.edit_form()` 声明的字段，保证覆写 `edit_form(&self)` 新增的字段在编辑页加载与保存后刷新时都能正确回显。
    fn edit_record_value(&self, record: &Self::Record) -> Value {
        projection::default_edit_record_value(self, record)
    }
    /// 详情页与记录动作读取、又不在 `form()` 与 `infolist()` 里的字段，支持点分路径；默认投影会把它们从记录里带上。漏声明时详情拿到空值或错误值。
    fn detail_fields() -> &'static [&'static str] {
        &[]
    }
    /// 详情与编辑表单读的记录投影，默认保留 `key_field`、`version_field`、`form()` 的顶层字段、`infolist()` 引用的字段与 `detail_fields()` 声明的字段，未声明的敏感列不进 store。序列化失败是实现错误。
    fn record_value(record: &Self::Record) -> Value {
        projection::default_record_value::<Self>(record)
    }
    /// 详情页加载记录时的异步投影钩子，默认委托 `record_value`；需要异步查表翻译外键雪花 ID 等只读展示字段时覆盖此方法。
    fn view_record_value(
        &self,
        _viewer: &Viewer,
        record: &Self::Record,
    ) -> impl Future<Output = Value> + Send {
        std::future::ready(Self::record_value(record))
    }
    /// 一条记录的身份；默认取 `record_value` 里 `key_field` 的文本再按 `FromStr` 解析，`key_field` 必须与 `Self::Id` 的文本形式一致。
    fn record_id(record: &Self::Record) -> Self::Id {
        projection::default_record_id::<Self>(record)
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
    ) -> impl ResourceReply<ResourceAccess> {
        defaults::access::<Self>(id.map(ToString::to_string))
    }
    /// 按页批量裁决多条记录权限：导出与列表翻页优先调用它以消除逐行 `access` 的 N+1 查询，返回值必须与 `ids` 等长且同序；缺省并发回退 `access`。
    fn authorize_batch(
        &self,
        viewer: &Viewer,
        ids: &[Self::Id],
    ) -> impl ResourceReply<Vec<ResourceAccess>> {
        defaults::authorize_batch(self, viewer, ids)
    }
    /// 列表一页的取数，必须将 viewer 的租户与行级条件应用于查询及总数统计；平铺列表只实现这一个方法即可。
    fn list(&self, viewer: &Viewer, query: &TableQuery) -> impl ResourceReply<RecordPage> {
        async move { Ok(self.records(viewer).load(query).await?) }
    }
    /// 树形子行与展开行的数据源，条件要求同 `list`；实现了它而没实现 `list` 时，列表页也从它取数。
    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        defaults::records::<Self>()
    }
    fn find(&self, _viewer: &Viewer, id: &Self::Id) -> impl ResourceReply<Self::Record> {
        defaults::find::<Self>(slots::id_input(id))
    }
    /// 是否参与 `Panel::with_global_search`。顶栏搜索框的占位文字据此列出能搜的范围；覆盖 `global_search` 的 Resource 同时覆盖它并返回 `true`。
    fn has_global_search() -> bool {
        Self::procedures().is_some_and(|procedures| procedures.search.is_some())
    }
    /// `Panel::with_global_search` 顶栏搜索取数：在 `access(viewer, None)` 放行 `List` 后调用，按 `query.term()` 返回至多 `query.limit()` 条记录，每条再经 `access` 核对 `View`。
    fn global_search(
        &self,
        _viewer: &Viewer,
        query: &SearchQuery,
    ) -> impl ResourceReply<Option<Vec<Self::Record>>> {
        projection::default_global_search::<Self>(query)
    }
    /// 只读 Resource 的 `access` 不放行写入，无需实现三个写操作；若 `access` 放行却未实现，页面提示操作未开放并记录 warn 日志。
    fn create(&self, _viewer: &Viewer, data: &Value) -> impl ResourceReply<Self::Id> {
        defaults::create::<Self>(data.clone())
    }
    /// 写入本身必须包含租户与行级条件，先查权限不能替代写入时的条件。
    fn update(&self, _viewer: &Viewer, id: &Self::Id, data: &Value) -> impl ResourceReply<()> {
        let input = slots::with_id(data, id);
        slot_write::<Self>(|procedures| procedures.update, "update", input)
    }
    /// 单列行内编辑，默认优先走 `patch` 槽位，否则委托给 `update`。
    fn inline_edit(
        &self,
        viewer: &Viewer,
        id: &Self::Id,
        _column: &str,
        data: &Value,
    ) -> impl ResourceReply<()> {
        defaults::inline_edit(self, viewer, id, data)
    }
    /// 拖拽重排回调，接收排序后的主键列表；默认走 `reorder` 槽位或返回未实现错误。
    fn reorder(&self, _viewer: &Viewer, ids: &[Self::Id]) -> impl ResourceReply<()> {
        defaults::reorder::<Self>(ids)
    }
    fn delete(&self, _viewer: &Viewer, id: &Self::Id) -> impl ResourceReply<()> {
        slot_write::<Self>(|p| p.delete, "delete", slots::id_input(id))
    }
    /// 回收站的一页：已软删除的记录，租户与行级条件同 `list`。`access(viewer, None)` 放行 `Restore` 时列表页顶部才有「回收站」切换。
    fn list_deleted(&self, _viewer: &Viewer, query: &TableQuery) -> impl ResourceReply<RecordPage> {
        projection::default_list_deleted::<Self>(query)
    }
    /// 恢复一条已删除的记录。回收站每行经 `access(viewer, Some(id))` 裁决，放行 `Restore` 的行才能恢复，`access` 因此要能对已删除的 id 作答；写入本身仍须带租户与行级条件。`SeaOrmStore::restore` 是现成实现。
    fn restore(&self, _viewer: &Viewer, id: &Self::Id) -> impl ResourceReply<()> {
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
    ) -> impl ResourceReply<bool> {
        defaults::authorize_action::<Self>(id.map(ToString::to_string))
    }
    /// 缺省调用动作槽位，input 是 `{ action, id }` 或 `{ action, ids, data }`；没有槽位时是「这项操作还没有开放」。
    fn run_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        data: &Value,
    ) -> impl ResourceReply<()> {
        let (id, ids) = super::action_slot::target(target);
        defaults::run_action::<Self>(action.to_owned(), id, ids, data.clone())
    }
    /// 表单页每次 mount 之后调用一次，返回值就是最终初始值。占号、写草稿、发通知这类一次性副作用只在 `reason` 为 `MountReason::Initial` 时执行。
    fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        form: Value,
    ) -> impl ResourceReply<Value> {
        async move { Ok(form) }
    }
    /// 新建与编辑页字段值真正变化后调用，`form` 改同表单字段或写 `$` 开头的展示状态；同一页事件串行，查询结果总在下一次输入前写完。见 `FLY.md`「字段变化后查数据」。
    fn on_form_change(
        &self,
        _viewer: &Viewer,
        _change: &FieldChange,
        _form: &mut FormChangeCtx<'_, '_>,
    ) -> impl ResourceReply<()> {
        async { Ok(()) }
    }
    /// 绑定当前操作者会话的一次性密文回显存储；`create` 或 `run_action` 写入后由页面首次渲染时原子取出并销毁。
    fn secret_reveal(&self) -> Option<&SecretRevealStore> {
        None
    }
    /// 绑定当前操作者与本次命令结果的页面级操作反馈存储；`create`、`update`、`delete`、`restore`、
    /// `run_action`、`mount_form` 或 `on_form_change` 写入 `Alert` 后，在当前页或跳转后的目标页顶部持久显示，直到关闭或下一次写操作。
    fn feedback(&self) -> Option<&ResourceFeedbackStore> {
        None
    }
    /// 提交在执行闸门（越权、表单校验、版本冲突）被拦下时的可选审计回调；渲染期权限预检绝不触发。
    fn on_submit_rejected(
        &self,
        _viewer: &Viewer,
        _rejection: &crate::SubmitRejection,
    ) -> impl Future<Output = ()> + Send {
        async {}
    }
    fn audit_entity() -> Option<&'static str> {
        None
    }
    fn audit_payload(_operation: &str, data: &Value) -> Value {
        data.clone()
    }
}
