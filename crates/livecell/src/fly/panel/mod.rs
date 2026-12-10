mod access;
mod api_tokens;
mod apps;
mod cluster;
mod dashboard;
mod defaults;
mod frame;
mod label;
mod layout;
mod locale;
mod navigation;
mod not_found;
mod notifications;
mod page;
mod relation;
mod resource;
mod routes;
mod search;
#[cfg(test)]
mod tests;
pub(crate) mod timezone;
mod topbar;

pub use crate::page::{DocumentLayout, PanelTheme, Radius};
pub use access::{AccountLinks, PanelAccess, NAVIGATION_DECISION_TIMEOUT};
pub use apps::{AppLink, AppSwitcherMode};
pub use cluster::Cluster;
pub use defaults::{PaginationMode, PanelDefaults, PanelTableDensity};
pub use frame::{collect_shells, FrameVisit, PanelFrame, PanelFramer, PanelShellHandle};
pub use label::{IntoLabel, Label};
pub use layout::{Layout, PanelShellLayout};
pub use locale::LocaleSwitcher;
pub use notifications::{PanelNotification, PanelNotificationPage, PanelNotificationSource};
pub use timezone::{
    MemoryTimezoneStore, TimezoneConfig, TimezoneError, TimezoneStore, TimezoneSwitcher, UtcRange,
    ViewerTimezone, ACTION_SET_TIMEZONE, TIMEZONE_COOKIE, TIMEZONE_COOKIE_MAX_AGE,
};
pub use topbar::{TopbarCtx, MENU_TENANT_LIMIT};

use access::{Deadlines, ErasedPanelAccess};

use crate::sdui::{
    Brand, Closure, ComponentBox, Html, IntoClosure, LiveComponent, LiveResult, MountCtx,
    RenderCtx, RouteSkeleton, Viewer,
};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

type Factory = Arc<dyn Fn(&MountCtx<'_>, &Deadlines) -> LiveResult<ComponentBox> + Send + Sync>;
/// 第二个参数是本 Panel 导航裁决的生效期限。
type Visibility = Arc<
    dyn Fn(Viewer, Duration) -> crate::sdui::ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;
type TopbarItem = Arc<dyn Fn(&RenderCtx<'_>, &TopbarCtx<'_>) -> Html + Send + Sync>;
/// 面包屑里列表与当前页之间的一段：标题与地址，例如从详情进入的编辑页插入详情。
type Crumb = Arc<dyn Fn(&MountCtx<'_>) -> Option<(String, String)> + Send + Sync>;

#[derive(Clone)]
struct Entry {
    path: String,
    label: Option<Label>,
    factory: Factory,
    visible: Option<Visibility>,
    crumb: Option<Crumb>,
    /// `Shared::groups` 的下标，`None` 是无标题的缺省组。
    group: Option<usize>,
    /// 跨页导航在途时的内容区占位形状，`None` 用通用页面形状。
    skeleton: Option<RouteSkeleton>,
    /// 所属业务 Cluster 的下标；存在时受 Cluster 权限门禁保护并共享渲染 `SubNavigation`。
    cluster: Option<usize>,
    /// Cluster 侧栏根入口的前缀匹配路径。
    cluster_root: Option<String>,
}

struct Shared {
    id: String,
    /// Panel 的首页地址，可含租户这类路由参数。
    base: String,
    brand: Brand,
    access: Arc<dyn ErasedPanelAccess>,
    tenant_parameter: Option<String>,
    topbar_items: Vec<TopbarItem>,
    sidebar_footers: Vec<Closure<Html>>,
    theme_switch: bool,
    theme: Option<PanelTheme>,
    account_menu: bool,
    account_links: Option<AccountLinks>,
    entries: Vec<Entry>,
    groups: Vec<Label>,
    clusters: Vec<cluster::ClusterMeta>,
    defaults: PanelDefaults,
    locale_switcher: Option<LocaleSwitcher>,
    timezone_switcher: Option<TimezoneSwitcher>,
    layout: Layout,
    deadlines: Deadlines,
    global_search: bool,
    searchers: Vec<search::Searcher>,
    notifications: Option<Arc<dyn PanelNotificationSource>>,
    api_tokens: Option<api_tokens::ApiTokensConfig>,
    apps: Vec<AppLink>,
    app_switcher_mode: AppSwitcherMode,
    app_launcher_url: Option<String>,
}

impl Shared {
    /// 生效的应用启动器地址：优先使用 `Panel::with_app_launcher` 显式配置，否则回退 `PanelAccess::app_launcher_url()`。
    pub(in crate::fly::panel) fn effective_app_launcher_url(&self) -> Option<String> {
        self.app_launcher_url
            .clone()
            .or_else(|| self.access.app_launcher_url())
            .and_then(|url| {
                let trimmed = url.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            })
    }
}

/// 带导出或导入动作的 Resource 等到 register 拿到 Panel 准入与外壳后才能交给 host。
type PendingTransfer = Box<
    dyn FnOnce(
            crate::fly::resource::transfer::PanelGate,
            PanelFramer,
        ) -> crate::fly::resource::transfer::TransferRoute
        + Send
        + Sync,
>;

/// Panel 统一注册和保护页面，Resource 仍负责记录级与操作级权限。
pub struct Panel {
    base: String,
    navigation_timeout: Duration,
    shared: Shared,
    default_api_tokens: Option<crate::fly::account::SharedApiTokenService>,
    transfers: Vec<PendingTransfer>,
    /// `relation` 收到父参数不在 base 里的关联页，register 时拒绝。
    invalid_relation: bool,
    procedures: resource::ProcedureChecks,
    /// `group` 闭包里注册的条目归入的分组。
    group: Option<usize>,
}

impl Panel {
    pub fn new(
        id: impl Into<String>,
        base: impl AsRef<str>,
        access: Arc<impl PanelAccess>,
    ) -> Self {
        let id = id.into();
        let base = crate::fly::ResourceRoutes::new(base).index();
        let default_api_tokens = access.api_tokens();
        let inherited_timezone_switcher = access.timezone_switcher();
        let mut defaults = PanelDefaults::new();
        if let Some(switcher) = &inherited_timezone_switcher {
            defaults = defaults.timezone(switcher.current_default_timezone().as_str());
        }
        Self {
            navigation_timeout: NAVIGATION_DECISION_TIMEOUT,
            shared: Shared {
                base: base.clone(),
                brand: Brand::make(id.clone()),
                id,
                account_links: access.account_links(),
                access,
                tenant_parameter: None,
                topbar_items: Vec::new(),
                sidebar_footers: Vec::new(),
                theme_switch: true,
                theme: None,
                account_menu: true,
                entries: Vec::new(),
                groups: Vec::new(),
                clusters: Vec::new(),
                defaults,
                locale_switcher: None,
                timezone_switcher: inherited_timezone_switcher,
                layout: Layout::side(),
                deadlines: Deadlines {
                    navigation: NAVIGATION_DECISION_TIMEOUT,
                    round: crate::fly::WIDGET_ROUND_TIMEOUT,
                },
                global_search: false,
                searchers: Vec::new(),
                notifications: None,
                api_tokens: None,
                apps: Vec::new(),
                app_switcher_mode: AppSwitcherMode::Auto,
                app_launcher_url: None,
            },
            default_api_tokens,
            transfers: Vec::new(),
            invalid_relation: false,
            procedures: resource::ProcedureChecks::default(),
            group: None,
            base,
        }
    }

    pub fn id(&self) -> &str {
        &self.shared.id
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn brand(mut self, brand: Brand) -> Self {
        self.shared.brand = brand;
        self
    }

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
    /// 优先级高于 [`PanelAccess::app_launcher_url`]。
    pub fn with_app_launcher(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        let trimmed = url.trim();
        self.shared.app_launcher_url = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self
    }

    /// 在顶栏末端追加一项，排在缺省账户菜单之前，可多次调用。render 期间调用，只组合 mount 时由 [`PanelAccess::profile`] 取得的资料，不查询 service；文案经 `ctx` 按 page locale 解析，组件用 `ctx.render(..)` 渲染。
    /// 要换掉缺省菜单时先 `without_account_menu()`，再在这里用 [`TopbarCtx::account_menu`] 取它的槽位与自己的条目组合，链接同样带回本页地址。
    pub fn topbar_item(
        mut self,
        render: impl Fn(&RenderCtx<'_>, &TopbarCtx<'_>) -> Html + Send + Sync + 'static,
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
    pub fn sidebar_footer(mut self, content: impl IntoClosure<Html>) -> Self {
        self.shared.sidebar_footers.push(content.into_closure());
        self
    }

    /// 隐藏顶栏默认明暗配色切换按钮（适用于锁定单一主题的后台）。
    pub fn without_theme_switch(mut self) -> Self {
        self.shared.theme_switch = false;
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

    /// 导航裁决每段的期限，缺省 [`NAVIGATION_DECISION_TIMEOUT`]。register 时取它与 runtime `command_timeout` 的 15% 中较小的一个，两段加上仪表盘一轮取数因此总在命令期限之内。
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
        });
        self
    }
}
