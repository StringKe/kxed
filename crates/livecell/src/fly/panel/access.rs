use crate::fly::authorize_bounded;
use crate::fly::panel::AppLink;
use crate::sdui::{ComponentFuture, Text, Viewer, ViewerProfile, WarnWindow};
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

/// Panel 每次进入页面、事件与推送时导航裁决的缺省期限，分两段计：当前页与导航条目的 `allows_paths` 一批，以及每个 Resource 条目的可见性裁决。`Panel::navigation_timeout` 按 Panel 覆盖，生效值不超过 `command_timeout` 的 15%。
pub const NAVIGATION_DECISION_TIMEOUT: Duration = Duration::from_secs(3);

/// 导航每段至多占 `command_timeout` 的 15%，仪表盘一轮至多占一半，余下 20% 留给资料、渲染与 mount 判定，卡住的导航裁决与卡片取数因此不会让页面以 mount 超时结束；缺省 20 秒时正好是 3 秒与 10 秒。
pub(super) fn navigation_budget(command_timeout: Duration, requested: Duration) -> Duration {
    requested.min(command_timeout * 3 / 20)
}

pub(super) fn round_budget(command_timeout: Duration) -> Duration {
    command_timeout / 2
}

/// register 时按 runtime 的 `command_timeout` 收紧后的期限：导航裁决每段，以及仪表盘一轮取数的上限。
#[derive(Clone, Copy)]
pub(super) struct Deadlines {
    pub navigation: Duration,
    pub round: Duration,
}

impl Deadlines {
    pub fn within(command_timeout: Duration, navigation: Duration) -> Self {
        Self {
            navigation: navigation_budget(command_timeout, navigation),
            round: round_budget(command_timeout),
        }
    }
}

/// 权限服务卡住时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static DECISION_TIMEOUTS: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

/// 记下一次到期的导航裁决，`path` 是被裁决的地址，`limit` 是这一段的生效期限。
pub(super) fn record_decision_timeout(panel: &str, path: &str, limit: Duration) {
    if let Some(suppressed) = DECISION_TIMEOUTS.admit() {
        tracing::warn!(
            target: "kxed::livecell",
            panel,
            path,
            timeout_ms = limit.as_millis() as u64,
            suppressed,
            "Fly panel navigation decision timed out"
        );
    }
}

/// 顶栏缺省账户菜单指向的账户页地址，都是整页跳转的普通 HTTP 页面；字段名与 `FlyAccounts` 的路由段同名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountLinks {
    /// 账户页，菜单同样带 `?return_to=<当前页>`，会话失效转登录页时据此回到原页。
    pub profile: String,
    /// 登录设备与活跃会话管理页，带 `?return_to=<当前页>`。
    pub sessions: String,
    /// GET 是退出确认页，确认表单 POST 才退出。菜单带 `?return_to=<当前页>`，确认页的「返回」回到那里。
    pub logout: String,
    /// GET 加 `?tenant=<id>&return_to=<当前页>` 是切换确认页，确认表单 POST 才经账户 service 变更可信身份。
    pub tenant: String,
    /// 模拟登录期间页头横幅的「退出模拟」：GET 是确认页，确认表单 POST 才换回真实操作者的登录。
    pub stop_impersonating: String,
}

/// 入口、事件和只读查询都重新裁决，导航是否显示不构成授权。实现方把这些方法写成 `async fn`。
pub trait PanelAccess: Send + Sync + 'static {
    fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> impl Future<Output = Result<bool, String>> + Send;

    /// 同一 viewer 的多条路径一次裁决，结果与 `paths` 顺序一致；实现可在此只校验一次会话，避免每个导航条目重复读取同一会话记录；逐路径裁决用 `authorize_bounded` 限制在途数量。
    fn allows_paths(
        &self,
        panel: &str,
        viewer: &Viewer,
        paths: &[String],
    ) -> impl Future<Output = Result<Vec<bool>, String>> + Send {
        authorize_bounded(paths.iter().map(|path| self.allows(panel, viewer, path)))
    }

    /// 显示名、角色与租户名，是 Panel 内 `ViewerProfile` 的唯一来源。Panel 在 mount 授权通过后取一次，交给顶栏条目与内层组件的 `ctx.viewer_profile()`；取失败时降级为空资料。租户只需当前租户与另外至多 `MENU_TENANT_LIMIT` 个。缺省为空资料。
    fn profile(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<ViewerProfile, String>> + Send {
        std::future::ready(Ok(ViewerProfile::default()))
    }

    /// 有地址时 Panel 在顶栏渲染缺省账户菜单。缺省为 `None`，`FlyAccounts` 给出自己的账户路由。
    fn account_links(&self) -> Option<AccountLinks> {
        None
    }

    /// `ViewerProfile::roles` 里的角色在缺省账户菜单头上的称呼，按页面语言解析；缺省为 `None`，显示存下的角色名。
    /// `FlyAccounts` 给出 `TenantRole::label` 与 `Operators::label` 登记的文案。
    fn role_label(&self, _role: &str) -> Option<Text> {
        None
    }

    /// 为 [`super::Panel::with_api_tokens`] 提供个人 API Token 服务；缺省为 `None`，`FlyAccounts` 对接账户所属 guard 的 `AuthSessions`。
    fn api_tokens(&self) -> Option<crate::fly::account::SharedApiTokenService> {
        None
    }

    /// 顶栏用户菜单里「个人 API 令牌」独立账户页地址（如 `/account/tokens`）；
    /// 缺省为 `None`，当 Panel 未单独调用 `with_api_tokens` 时由 `topbar` 自动回退读取并附带 `?return_to=...`。
    fn account_tokens_url(&self) -> Option<String> {
        None
    }

    /// 返回当前 `viewer` 有权进入的跨应用侧栏链接列表；缺省返回空列表。
    fn accessible_apps(&self, _viewer: &Viewer) -> impl Future<Output = Vec<AppLink>> + Send {
        std::future::ready(Vec::new())
    }

    /// 返回由宿主 `[fly]` 配置自动继承的业务时区切换器；缺省为 `None`，可由 `Panel::timezone_switcher` 显式覆盖。
    fn timezone_switcher(&self) -> Option<crate::fly::panel::TimezoneSwitcher> {
        None
    }

    /// 返回完整应用启动器（App Launcher）跳转地址；缺省为 `None`，可由 `Panel::with_app_launcher` 显式覆盖。
    fn app_launcher_url(&self) -> Option<String> {
        None
    }
}

/// Panel 以 `Arc<dyn>` 持有裁决者，而返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
pub(crate) trait ErasedPanelAccess: Send + Sync + 'static {
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> ComponentFuture<'a, Result<bool, String>>;

    fn allows_paths<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        paths: &'a [String],
    ) -> ComponentFuture<'a, Result<Vec<bool>, String>>;

    fn profile<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<ViewerProfile, String>>;

    fn role_label(&self, role: &str) -> Option<Text>;

    fn account_tokens_url(&self) -> Option<String>;

    fn accessible_apps<'a>(&'a self, viewer: &'a Viewer) -> ComponentFuture<'a, Vec<AppLink>>;

    fn app_launcher_url(&self) -> Option<String>;
}

impl<A: PanelAccess> ErasedPanelAccess for A {
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> ComponentFuture<'a, Result<bool, String>> {
        Box::pin(PanelAccess::allows(self, panel, viewer, path))
    }

    fn allows_paths<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        paths: &'a [String],
    ) -> ComponentFuture<'a, Result<Vec<bool>, String>> {
        Box::pin(PanelAccess::allows_paths(self, panel, viewer, paths))
    }

    fn profile<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<ViewerProfile, String>> {
        Box::pin(PanelAccess::profile(self, viewer))
    }

    fn role_label(&self, role: &str) -> Option<Text> {
        PanelAccess::role_label(self, role)
    }

    fn account_tokens_url(&self) -> Option<String> {
        PanelAccess::account_tokens_url(self)
    }

    fn accessible_apps<'a>(&'a self, viewer: &'a Viewer) -> ComponentFuture<'a, Vec<AppLink>> {
        Box::pin(PanelAccess::accessible_apps(self, viewer))
    }

    fn app_launcher_url(&self) -> Option<String> {
        PanelAccess::app_launcher_url(self)
    }
}
