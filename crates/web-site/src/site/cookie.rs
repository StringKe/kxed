//! 站点级会话 Cookie 覆写配置模型。

/// 站点级会话 Cookie `SameSite` 覆写值。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SiteSameSite {
    Strict,
    Lax,
    None,
}

/// 按站点或路径组覆写的会话 Cookie 属性集合；未设置项继承全局 `SessionConfig`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SiteSessionCookieOverride {
    pub name: Option<String>,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub same_site: Option<SiteSameSite>,
    pub secure: Option<bool>,
    pub http_only: Option<bool>,
    pub partitioned: Option<bool>,
}

impl SiteSessionCookieOverride {
    /// 构造空覆写集合。
    pub fn new() -> Self {
        Self::default()
    }

    /// 构造嵌入式第三方 iframe 所需的 CHIPS Cookie 策略（`SameSite=None; Secure; Partitioned`）。
    pub fn partitioned_iframe() -> Self {
        Self::new()
            .with_same_site(SiteSameSite::None)
            .with_secure(true)
            .with_partitioned(true)
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_domain(mut self, domain: impl Into<String>) -> Self {
        self.domain = Some(domain.into());
        self
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_same_site(mut self, same_site: SiteSameSite) -> Self {
        self.same_site = Some(same_site);
        self
    }

    pub fn with_secure(mut self, secure: bool) -> Self {
        self.secure = Some(secure);
        self
    }

    pub fn with_http_only(mut self, http_only: bool) -> Self {
        self.http_only = Some(http_only);
        self
    }

    pub fn with_partitioned(mut self, partitioned: bool) -> Self {
        self.partitioned = Some(partitioned);
        self
    }

    /// 是否未声明任何覆写字段。
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.domain.is_none()
            && self.path.is_none()
            && self.same_site.is_none()
            && self.secure.is_none()
            && self.http_only.is_none()
            && self.partitioned.is_none()
    }

    /// 叠加更具体作用域的覆写字段。
    pub fn merge_overlay(&self, overlay: &Self) -> Self {
        Self {
            name: overlay.name.clone().or_else(|| self.name.clone()),
            domain: overlay.domain.clone().or_else(|| self.domain.clone()),
            path: overlay.path.clone().or_else(|| self.path.clone()),
            same_site: overlay.same_site.or(self.same_site),
            secure: overlay.secure.or(self.secure),
            http_only: overlay.http_only.or(self.http_only),
            partitioned: overlay.partitioned.or(self.partitioned),
        }
    }
}

/// 按站点或路径组声明的会话处理策略。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum SiteSessionPolicy {
    /// 沿用全进程默认会话配置。
    #[default]
    Default,
    /// 完全无状态跳过 Session 与 Cookie 认证，保证响应零 `Set-Cookie`。
    Stateless,
    /// 在全局会话配置基础上覆写 Cookie 属性。
    Override(SiteSessionCookieOverride),
}

impl SiteSessionPolicy {
    /// 当前策略是否为无状态零 Cookie 模式。
    pub fn is_stateless(&self) -> bool {
        matches!(self, Self::Stateless)
    }

    pub(super) fn merge_overlay(&self, overlay: &Self) -> Self {
        match (self, overlay) {
            (_, Self::Default) => self.clone(),
            (_, Self::Stateless) => Self::Stateless,
            (Self::Override(base), Self::Override(extra)) => {
                Self::Override(base.merge_overlay(extra))
            }
            (_, Self::Override(extra)) => Self::Override(extra.clone()),
        }
    }
}
