use super::HookAmbient;
use std::borrow::Cow;

/// 当前渲染所处的布局壳类型，供 `HookScope::Layout` 精准匹配。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HookLayoutKind {
    #[default]
    Unknown,
    Document,
    StaticDocument,
    Page,
    App,
    PanelSide,
    PanelTop,
    PanelMix,
    Simple,
}

/// 认证与账户页类型（含首次改密与强制两步验证绑定页），与 `AccountHook` 正交组合。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookAccountPageKind {
    Login,
    Register,
    Challenge,
    Logout,
    TenantSwitch,
    Impersonate,
    StopImpersonating,
    TotpEnroll,
    PasswordSetup,
    TotpSetup,
    Profile,
    Sessions,
    Tokens,
    Passkeys,
}

/// 资源页类型，供 `HookScope::ResourcePage` 精准匹配。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookResourcePageKind {
    List,
    Create,
    Edit,
    View,
}

/// 页面 override 与 render hooks 的协作模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverrideHookMode {
    /// 先执行 override；仅返回 Page 时应用 hooks，返回 Response 时跳过全部 hooks。
    #[default]
    ApplyToPageOutcome,
    /// 完全绕过该页 hooks。
    BypassHooks,
}

/// 渲染钩子生效范围，支持布尔组合（All / Any / Not）与路径段边界前缀匹配。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HookScope {
    #[default]
    Global,
    Panel(Cow<'static, str>),
    Layout(HookLayoutKind),
    Resource(Cow<'static, str>),
    ResourcePage(HookResourcePageKind),
    AccountPage(HookAccountPageKind),
    RoutePrefix(Cow<'static, str>),
    StatusError,
    StatusCode(u16),
    Widget(Cow<'static, str>),
    All(Vec<HookScope>),
    Any(Vec<HookScope>),
    Not(Box<HookScope>),
}

impl HookScope {
    pub fn panel(id: impl Into<Cow<'static, str>>) -> Self {
        Self::Panel(id.into())
    }

    pub fn resource(slug: impl Into<Cow<'static, str>>) -> Self {
        Self::Resource(slug.into())
    }

    pub fn route_prefix(prefix: impl Into<Cow<'static, str>>) -> Self {
        Self::RoutePrefix(prefix.into())
    }

    pub fn widget(id: impl Into<Cow<'static, str>>) -> Self {
        Self::Widget(id.into())
    }

    pub fn all(scopes: impl IntoIterator<Item = HookScope>) -> Self {
        Self::All(scopes.into_iter().collect())
    }

    pub fn any(scopes: impl IntoIterator<Item = HookScope>) -> Self {
        Self::Any(scopes.into_iter().collect())
    }

    pub fn negated(scope: HookScope) -> Self {
        Self::Not(Box::new(scope))
    }

    pub fn matches(&self, ambient: &HookAmbient<'_>) -> bool {
        match self {
            Self::Global => true,
            Self::Panel(id) => ambient.panel_id == Some(id.as_ref()),
            Self::Layout(layout) => ambient.layout == *layout,
            Self::Resource(slug) => ambient.resource_slug == Some(slug.as_ref()),
            Self::ResourcePage(kind) => ambient.resource_page_kind == Some(*kind),
            Self::AccountPage(kind) => ambient.account_page_kind == Some(*kind),
            Self::RoutePrefix(prefix) => route_matches_prefix(ambient.route_path, prefix.as_ref()),
            Self::StatusError => ambient.status_code.is_some_and(|code| code >= 400),
            Self::StatusCode(code) => ambient.status_code == Some(*code),
            Self::Widget(id) => ambient.widget_id == Some(id.as_ref()),
            Self::All(scopes) => scopes.iter().all(|scope| scope.matches(ambient)),
            Self::Any(scopes) => scopes.iter().any(|scope| scope.matches(ambient)),
            Self::Not(scope) => !scope.matches(ambient),
        }
    }
}

fn route_matches_prefix(route: &str, prefix: &str) -> bool {
    let route_path = route.split('?').next().unwrap_or(route);
    let normalized = prefix.trim_end_matches('/');
    if normalized.is_empty() {
        return route_path.starts_with('/');
    }
    if route_path == normalized {
        return true;
    }
    route_path
        .strip_prefix(normalized)
        .is_some_and(|rest| rest.starts_with('/'))
}
