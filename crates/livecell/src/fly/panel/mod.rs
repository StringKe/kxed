mod access;
mod api_tokens;
mod apps;
mod badges;
mod cluster;
mod config;
mod dashboard;
pub(crate) mod defaults;
mod fly_page;
mod frame;
mod frame_app;
mod frontend;
mod hook_runtime;
mod label;
mod layout;
mod locale;
mod navigation;
mod not_found;
mod notifications;
mod page;
mod relation;
mod resource;
mod resource_override;
mod routes;
mod search;
#[cfg(test)]
mod tests;
pub(crate) mod timezone;
mod topbar;

pub use crate::page::{DocumentLayout, PanelTheme, Radius};
pub use access::{AccountLinks, PanelAccess, NAVIGATION_DECISION_TIMEOUT};
pub use apps::{AppLink, AppSwitcherMode};
pub use badges::PanelBadge;
pub use cluster::Cluster;
pub use defaults::{PaginationMode, PanelDefaults, PanelTableDensity};
pub use frame::{
    collect_shells, FrameVisit, PanelFrame, PanelFrameView, PanelFramer, PanelShellHandle,
};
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
    Brand, ComponentBox, LiveResult, MountCtx, RenderCtx, RenderSink, RouteSkeleton, SchemaNode,
    Viewer,
};
use std::sync::Arc;
use std::time::Duration;

type Factory = Arc<dyn Fn(&MountCtx<'_>, &Deadlines) -> LiveResult<ComponentBox> + Send + Sync>;
/// 第二个参数是本 Panel 导航裁决的生效期限。
type Visibility = Arc<
    dyn Fn(Viewer, Duration) -> crate::sdui::ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;
type TopbarItem = Arc<dyn Fn(&RenderCtx<'_>, &TopbarCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;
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
    /// 内层页面是否自带 `ResourcePage` 壳（为 `true` 时由内层独占 `PageHook::PageStart/PageEnd`）。
    has_inner_page: bool,
    /// 内页事件返回 `LiveError::forbidden` 时是否清空内页并展示 `ResultView::forbidden`（同时保留拒绝回执）。
    clear_on_forbidden_event: bool,
    /// 导航条目上的业务角标，只对带 `label` 的条目生效。
    badge: Option<Arc<PanelBadge>>,
}

struct Shared {
    id: String,
    /// Panel 的首页地址，可含租户这类路由参数。
    base: String,
    brand: Brand,
    access: Arc<dyn ErasedPanelAccess>,
    tenant_parameter: Option<String>,
    topbar_items: Vec<TopbarItem>,
    sidebar_footers: Vec<SchemaNode>,
    theme_switch: bool,
    collapsible_groups: bool,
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
    render_hooks: Arc<crate::hooks::RenderHookRegistry>,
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

/// 带导出或导入动作的 Resource 等到 register 拿到 Panel 准入、外壳与全局默认值后才能交给 host。
type PendingTransfer = Box<
    dyn FnOnce(
            crate::fly::resource::transfer::PanelGate,
            PanelFramer,
            PanelDefaults,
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
    frontend: Vec<frontend::PendingFrontend>,
    /// `relation` 收到父参数不在 base 里的关联页，register 时拒绝。
    invalid_relation: bool,
    procedures: resource::ProcedureChecks,
    /// `group` 闭包里注册的条目归入的分组。
    group: Option<usize>,
    /// 最近一次注册调用新增条目的起始下标，供 `.clear_on_forbidden_event()` 等链式页级开关定位整组页面。
    last_entry_start: Option<usize>,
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
                collapsible_groups: true,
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
                render_hooks: Arc::new(crate::hooks::RenderHookRegistry::new()),
            },
            default_api_tokens,
            transfers: Vec::new(),
            frontend: Vec::new(),
            invalid_relation: false,
            procedures: resource::ProcedureChecks::default(),
            group: None,
            last_entry_start: None,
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
}
