//! 自定义页面契约：与 `ResourceContract`、`DashboardContract` 并列，
//! 让非 CRUD 页面用同一套协议自由组合 `PageTabs`、`FlyForm`、`PageActions`、`FlyTable`、`PageGrid` 与任意 SDUI 组件。

use super::{PageBody, PageScope, PageState, PageWorkbench};
use crate::fly::{RefreshPolicy, ResourceAction, ResourceError};
use crate::sdui::panel::HelpAction;
use crate::sdui::{
    ComponentEvent, EventCtx, HeadTag, LiveResult, MountCtx, PageLanguage, PreEscaped, QueryCtx,
    RenderCtx, RouteSkeleton, SchemaNode, Script, StreamItem, StreamSpec, Style, TableState,
    TopicMessage, Viewer,
};
use serde_json::Value;
use std::future::Future;

/// 自定义 Fly 页面契约：一处声明路由、导航、权限与页头动作，生命周期与错误页由 [`super::FlyPage`] 统一托管。
pub trait PageContract: Send + Sync + 'static {
    /// 相对 Panel 或 Cluster 前缀的路由路径（例如 `"portal-settings"` 或 `"/demo-rtp"`）。
    fn route() -> &'static str;

    /// 导航条目、页头与 `<title>` 的默认名称。
    fn localized_label(page: &impl PageLanguage) -> String;

    /// 侧栏导航图标；缺省不设，折叠侧栏时显示名称首字。
    fn icon() -> Option<PreEscaped<String>> {
        None
    }

    /// 静态默认副标题；需要按运行时状态变化时覆写 [`Self::subheading`]。
    fn description(_page: &impl PageLanguage) -> Option<String> {
        None
    }

    /// 跨页导航在途时的占位骨架形状。表单页用 `RouteSkeleton::form(&schema)` 按声明推导，看板用 `RouteSkeleton::Dashboard`。
    fn skeleton() -> Option<RouteSkeleton> {
        None
    }

    /// 是否在侧栏导航中展示入口；设为 `false` 可作为隐藏业务页仍复用完整权限与页头壳层。
    fn is_in_navigation() -> bool {
        true
    }

    /// 页面级权限裁决：同时驱动 Panel 侧栏可见性、mount 403/503 与 event/query 实时复核。
    /// 返回 `Ok(true)` 放行、`Ok(false)` 拒绝，`Err` 为权限后端异常（可重试时回 503）。
    fn allows(&self, _viewer: &Viewer) -> impl Future<Output = Result<bool, ResourceError>> + Send {
        std::future::ready(Ok(true))
    }

    /// 挂载初始化（仅在 `allows` 放行后执行），适合加载基础只读数据；已注册到 `PageWorkbench` 的部件会在本方法之后自动挂载。
    fn mount(
        &mut self,
        _ctx: &mut MountCtx<'_>,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        std::future::ready(Ok(()))
    }

    /// 一次声明式注册页内标准部件（`PageTabs`、`FlyForm`、`FlyTable`）与 `RefreshPlan`；
    /// 注册后由 `FlyPage` 自动托管挂载、事件路由、声明式拓扑刷新、状态聚合与权限撤销清理。
    fn configure(&self, _workbench: &mut PageWorkbench<Self>)
    where
        Self: Sized,
    {
    }

    /// 挂载或 `RefreshTarget::State` 触发时同步业务模型状态（例如按最新 `PageScope` 重读当前市场规则）。
    fn sync_state(
        &mut self,
        _scope: &PageScope,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        std::future::ready(Ok(()))
    }

    /// 声明页头动作（仅接受 `ActionScope::Page`，如 `ResourceAction::page("refresh")`）；
    /// 授权过滤、Popconfirm、Modal 独立作用域校验与 3 键溢出「更多」菜单由 `FlyPage` 自动托管。
    fn actions(&self) -> Vec<ResourceAction> {
        Vec::new()
    }

    /// 页头 `ResourceAction::query_link` 动作取查询串的表格，写 `Some(self.table.state())`；缺省 `None` 时这类动作不显示。
    fn query_link_table(&self) -> Option<&TableState> {
        None
    }

    /// 裁决单个页头动作权限（仅在页面 `allows` 放行后调用，默认放行）。
    fn authorize_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
    ) -> impl Future<Output = Result<bool, ResourceError>> + Send {
        std::future::ready(Ok(true))
    }

    /// 声明了 `.with_preview()` 的页头动作在第 1 步提交时调用；返回 `Some` 展示预览摘要并等待确认，返回 `None` 仍进入确认框并写明没有预览详情，确认前不执行 `run_action`。
    fn preview_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _data: &Value,
    ) -> impl Future<Output = Result<Option<crate::fly::resource::OperationPreview>, ResourceError>> + Send
    {
        std::future::ready(Ok(None))
    }

    /// 执行页头动作（已通过实时鉴权与 Modal 表单校验），可直接刷新表单与附属表。
    /// 未绑定 procedure 且未覆写本方法时返回明确未实现错误，避免发出假成功提示。
    fn run_action(
        &mut self,
        action: &str,
        _data: &Value,
        _ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        tracing::warn!(
            target: "kxed::livecell",
            route = Self::route(),
            action,
            "PageContract action has no bound procedure and does not override run_action"
        );
        std::future::ready(Err(ResourceError::builtin(
            crate::fly::resource::ResourceErrorKind::Failed,
            "fly-operation-not-implemented",
        )))
    }

    /// 处理除托管页头动作外的页面事件（如 `FlyForm`、`PageTabs`、`FlyTable` 或自定义事件）。
    fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        std::future::ready(Ok(()))
    }

    /// 处理只读查询（已通过 `authorize_query` 实时权限复核）。
    fn query(
        &self,
        _event: ComponentEvent,
        _ctx: &mut QueryCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        std::future::ready(Ok(()))
    }

    /// 动态页头主标题，默认取 `Self::localized_label`。
    fn heading(&self, page: &impl PageLanguage) -> String {
        Self::localized_label(page)
    }

    /// 动态文档标题 `<title>`，默认取 `Self::localized_label`。
    fn document_title(&self, page: &impl PageLanguage) -> String {
        Self::localized_label(page)
    }

    /// 动态副标题，默认取 `Self::description`。
    fn subheading(&self, page: &impl PageLanguage) -> Option<String> {
        Self::description(page)
    }

    /// 可选的页头状态徽标（渲染在主标题右侧）。
    fn header_status(&self, _ctx: &RenderCtx<'_>) -> Option<SchemaNode> {
        None
    }

    /// 页头右侧的次要信息，每项一条文字，例如更新时间、更新人；有动作按钮时排在按钮左边。
    fn header_meta(&self, _page: &impl PageLanguage) -> Vec<String> {
        Vec::new()
    }

    /// 可选的页头帮助/说明弹窗入口。
    fn help_action(&self, _page: &impl PageLanguage) -> Option<HelpAction> {
        None
    }

    /// 汇总页内各积木的 `schema_state()`（通过 `state.form(..)` / `state.table(..)` 自动合并）。
    fn schema_state(&self, _state: &mut PageState) {}

    /// 同步渲染页面正文，通过 [`PageBody`] 自由编排积木与 SDUI 组件。
    fn render(&self, body: &mut PageBody<'_>);

    /// 权限撤销或终局失败时清理页内敏感数据，防止错误态残留旧状态。
    fn clear_state(&mut self) {}

    /// 内页事件返回拒权时是否通知 Panel 清空外层挂载的内页实例。
    fn should_clear_on_forbidden_event(&self) -> bool {
        false
    }

    /// 页面级自动刷新策略（topic 订阅合并窗口与定时轮询）；缺省 `None` 不开启自动刷新。
    fn refresh_policy(&self) -> Option<RefreshPolicy> {
        None
    }

    /// 页面声明的 `<head>` 标签；缺省为空。
    fn head(&self) -> Vec<HeadTag> {
        Vec::new()
    }

    /// 页面声明的额外服务端流；缺省为空。
    fn streams(&self) -> Vec<StreamSpec> {
        Vec::new()
    }

    /// 接收页面自定义流的元素；缺省跳过渲染。
    fn on_stream(
        &mut self,
        _item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        ctx.skip_render();
        std::future::ready(Ok(()))
    }

    /// 接收发布到本页订阅 topic 的消息；缺省跳过渲染。
    fn info(
        &mut self,
        _message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        ctx.skip_render();
        std::future::ready(Ok(()))
    }

    /// 附加样式表（`ResourcePage::styles()` 已由 `FlyPage` 自动附带）。
    fn styles(&self) -> Vec<Style> {
        Vec::new()
    }

    /// 附加脚本。
    fn scripts(&self) -> Vec<Script> {
        Vec::new()
    }
}
