use super::{
    access, routes, AppLink, AppSwitcherMode, Entry, IntoLabel, Panel, PanelNotificationSource,
    PanelTheme, TopbarCtx, Visibility,
};
use crate::hooks::{RenderHookCtx, RenderHookRegistration, RenderHookRegistry, RenderHookSlot};
use crate::sdui::{
    ComponentBox, LiveComponent, RenderCtx, RenderSink, RouteSkeleton, SchemaComponent, SchemaNode,
    Viewer,
};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

impl Panel {
    /// 在侧栏顶部放多应用切换下拉菜单，配合多后台 SSO（`FlySsoConfig`）在多个 Fly 后台之间跳转。
    /// 列表为空时不渲染任何 DOM；条目一律走浏览器整页跳转，不经 Livecell 内部拦截。
    pub fn with_apps(mut self, apps: impl IntoIterator<Item = AppLink>) -> Self {
        self.shared.apps = apps.into_iter().collect();
        self
    }

    /// 指定多应用切换器的展示形态（默认 [`AppSwitcherMode::Auto`] 按数量与分类/二级目录自适应）。
    pub fn app_switcher_mode(mut self, mode: AppSwitcherMode) -> Self {
        self.shared.app_switcher_mode = mode;
        self
    }

    /// 配置完整应用启动器（App Launcher）跳转地址；为空或仅空白时忽略。
    /// 此处设置的地址优先于 [`PanelAccess::app_launcher_url`](super::PanelAccess::app_launcher_url)。
    pub fn with_app_launcher(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        let trimmed = url.trim();
        self.shared.app_launcher_url = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 在统一 RenderHook 注册表中注册渲染钩子（支持 `DocumentHook` / `ShellHook` / `PageHook` 等全部槽位）。
    pub fn with_render_hook<F>(mut self, slot: impl Into<RenderHookSlot>, handler: F) -> Self
    where
        F: Fn(&RenderHookCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    {
        Arc::make_mut(&mut self.shared.render_hooks).register(slot, handler);
        self
    }

    /// 注册带作用域、权重或谓词的完整 [`RenderHookRegistration`]。
    pub fn with_render_hook_registration(mut self, registration: RenderHookRegistration) -> Self {
        Arc::make_mut(&mut self.shared.render_hooks).add(registration);
        self
    }

    /// 返回 Panel 共享的统一渲染钩子注册表，可直接传给 `DocumentLayout::with_render_hooks` 贯通到文档层。
    pub fn render_hooks(&self) -> Arc<RenderHookRegistry> {
        self.shared.render_hooks.clone()
    }

    /// 在账户菜单前追加顶栏项，可多次调用。复用挂载时由 [`PanelAccess::profile`](super::PanelAccess::profile) 取得的资料，不再查询服务。
    /// 用 `ctx` 按页面语言解析文案，用 `ctx.render(..)` 渲染组件。
    /// 替换默认菜单时先调用 `without_account_menu()`，再用 [`TopbarCtx::account_menu`] 组合原有槽位与新条目，保留本页返回地址。
    pub fn topbar_item(
        mut self,
        render: impl Fn(&RenderCtx<'_>, &TopbarCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    ) -> Self {
        self.shared.topbar_items.push(Arc::new(render));
        self
    }

    /// 在顶栏右侧、`topbar_item` 之前放跨 Resource 的全局搜索框。
    /// 实现了 [`crate::fly::ResourceContract::global_search`] 的 Resource 各成一组，一次搜索的全部分组以仪表盘一轮取数的期限为界；`PanelAccess` 拒绝其列表地址或 viewer 不能进列表的 Resource 不出现，每条结果另经 `access` 核对 `View`。
    pub fn with_global_search(mut self) -> Self {
        self.shared.global_search = true;
        self
    }

    /// 在顶栏右侧、全局搜索之后放通知中心：铃铛带未读数，点开 Drawer 分页列出登录者的站内信。只给登录的 viewer 渲染；
    /// `source` 的 `topic` 给出时页面订阅它，新通知到达即刷新，否则在进入页面、打开 Drawer 与标记已读时重取。
    pub fn database_notifications(mut self, source: Arc<dyn PanelNotificationSource>) -> Self {
        self.shared.notifications = Some(source);
        self
    }

    /// 不渲染缺省账户菜单；`topbar_item` 照常渲染，仍能经 [`TopbarCtx::account_menu`] 取得它的槽位。
    pub fn without_account_menu(mut self) -> Self {
        self.shared.account_menu = false;
        self
    }

    /// 在侧栏底部追加内容（如版本号、环境标识或辅助链接），可多次调用。
    pub fn sidebar_footer(mut self, content: impl SchemaComponent) -> Self {
        self.shared
            .sidebar_footers
            .push(SchemaNode::component(content));
        self
    }

    /// 隐藏顶栏默认明暗配色切换按钮（适用于锁定单一主题的后台）。
    pub fn without_theme_switch(mut self) -> Self {
        self.shared.theme_switch = false;
        self
    }

    /// 侧栏导航分组一直展开，分组标题不带折叠箭头。分组少、条目短的后台用它省掉一层交互。
    pub fn without_collapsible_groups(mut self) -> Self {
        self.shared.collapsible_groups = false;
        self
    }

    /// 配置 Panel 级主题（品牌主色派生 CSS 变量、圆角、默认明暗模式与自定义 token）；
    /// 自动通过 `<head>` 注入变量块，并可通过 `current_theme()` 同步到 `page::Layout::theme`。
    pub fn theme(mut self, theme: PanelTheme) -> Self {
        self.shared.theme = Some(theme);
        self
    }

    pub fn current_theme(&self) -> Option<&PanelTheme> {
        self.shared.theme.as_ref()
    }

    /// 设置每段导航裁决的时限，默认值见 [`super::NAVIGATION_DECISION_TIMEOUT`]。
    /// 注册时，每段时限最多占运行时 `command_timeout` 的 15%，为两段裁决后的仪表盘查询留出时间。
    pub fn navigation_timeout(mut self, timeout: Duration) -> Self {
        self.navigation_timeout = timeout;
        self
    }

    /// 路径中的租户必须等于已认证 Viewer 的租户，切换身份由账户服务完成。
    pub fn tenant_parameter(mut self, name: impl Into<String>) -> Self {
        self.shared.tenant_parameter = Some(name.into());
        self
    }

    /// 注册有导航入口的页面。`label` 收固定文案，或按 page 语言取名字的 `Label::new(|page| ..)`，要图标时接 `.icon(icon)`，与 dashboard、resource 的条目同一种模型。
    pub fn page<C, F>(self, path: impl AsRef<str>, label: impl IntoLabel, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.navigable_page(path.as_ref(), label, factory, None, None)
    }

    /// 注册有导航入口的页面并显式绑定跨页导航占位骨架，不受后续链式调用顺序影响。
    pub fn page_with_skeleton<C, F>(
        self,
        path: impl AsRef<str>,
        label: impl IntoLabel,
        skeleton: RouteSkeleton,
        factory: F,
    ) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.navigable_page(path.as_ref(), label, factory, None, Some(skeleton))
    }

    /// 与 `page` 相同，另按 viewer 裁剪导航条目：`Ok(false)` 隐藏，`Err` 是裁决本身失败，整次导航裁决失败；到期按拒绝隐藏。
    /// 条目隐藏不替代页面自己的授权，页面仍要在 mount 与事件里拒绝不该进来的 viewer。
    pub fn authorized_page<C, F, A, Fut>(
        self,
        path: impl AsRef<str>,
        label: impl IntoLabel,
        factory: F,
        authorize: A,
    ) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
        A: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, String>> + Send + 'static,
    {
        let entry = routes::join(&self.base, path.as_ref());
        let (panel, authorize) = (self.shared.id.clone(), Arc::new(authorize));
        let visible: Visibility = Arc::new(move |viewer, limit| {
            let (panel, entry, authorize) = (panel.clone(), entry.clone(), authorize.clone());
            // 与 Resource 条目同一批构造，期限从这一批开始算。
            let deadline = tokio::time::Instant::now() + limit;
            Box::pin(async move {
                let Ok(decision) = tokio::time::timeout_at(deadline, authorize(viewer)).await
                else {
                    access::record_decision_timeout(&panel, &entry, limit);
                    return Ok(false);
                };
                decision
            })
        });
        self.navigable_page(path.as_ref(), label, factory, Some(visible), None)
    }

    fn navigable_page<C, F>(
        mut self,
        path: &str,
        label: impl IntoLabel,
        factory: F,
        visible: Option<Visibility>,
        skeleton: Option<RouteSkeleton>,
    ) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.procedures
            .page(&routes::join(&self.base, path), &factory);
        self.last_entry_start = Some(self.shared.entries.len());
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path),
            label: Some(label.into_label()),
            factory: Arc::new(move |_, _| Ok(ComponentBox::new(factory()))),
            visible,
            crumb: None,
            group: self.group,
            skeleton,
            cluster: None,
            cluster_root: None,
            has_inner_page: false,
            clear_on_forbidden_event: false,
            badge: None,
        });
        self
    }

    /// 隐藏页面仍经过相同的 Panel 权限检查，可用于详情和专用工作流。
    pub fn hidden_page<C, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.procedures
            .page(&routes::join(&self.base, path.as_ref()), &factory);
        self.last_entry_start = Some(self.shared.entries.len());
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: None,
            factory: Arc::new(move |_, _| Ok(ComponentBox::new(factory()))),
            visible: None,
            crumb: None,
            group: self.group,
            skeleton: None,
            cluster: None,
            cluster_root: None,
            has_inner_page: false,
            clear_on_forbidden_event: false,
            badge: None,
        });
        self
    }
}
