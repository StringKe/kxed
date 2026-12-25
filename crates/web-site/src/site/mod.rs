//! 多站点主机捕获与前置站点策略契约：由主机路由前置层解析并写入请求扩展，供 Security、Session、Auth 与 I18n 无锁读取。

mod cookie;
#[cfg(test)]
mod tests;

pub use cookie::{SiteSameSite, SiteSessionCookieOverride, SiteSessionPolicy};

use kxed_core::http::Extensions;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::request::Parts;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

/// 泛域名主机模板匹配提取出的命名捕获集合（例如 `{slug}.{role}.example.com`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostCaptures(Arc<BTreeMap<String, String>>);

impl HostCaptures {
    /// 从键值对构造只读主机捕获集合。
    pub fn new(params: BTreeMap<String, String>) -> Self {
        Self(Arc::new(params))
    }

    /// 读取指定参数名的捕获值。
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// 遍历全部捕获到的 `(参数名, 参数值)`。
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// 捕获参数数量。
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// 是否未捕获到任何主机参数。
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for HostCaptures {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.extensions.get::<Self>().cloned().unwrap_or_default())
    }
}

/// 按站点或路径组声明的认证准入策略：在前置 `SitePolicy` 阶段绑定并在 `AuthLayer` 中优先于进程全局 `PathPolicy` 判定，隔离多域名站群的认证边界。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SiteAuthPolicy {
    /// 沿用全进程 `[auth]` 配置与全局 `PathPolicy`（单站点默认行为）。
    #[default]
    Default,
    /// 要求认证（覆盖全局 `default_policy`、`anonymous_paths` 与其他域名的公开 procedure 路由匹配，如 `GET /{code}`）；
    /// 仍放行插件经 `AnonymousPaths` 登记的框架匿名/透传路径（登录页、账户路由、Livecell 静态资产与语言切换等）及 `/_rpc/_client.js`、`/_rpc/ws`。
    Required,
    /// 允许匿名访问：仍解析请求携带的可选凭据，未登录时不拦截 401/302；已登记的透传规则仍跳过凭据校验。
    Anonymous,
    /// 凭据透传：跳过 `AuthLayer` 全部凭据提取与校验，原样保留 `Authorization` 头且不注入 Cookie 身份。
    Passthrough,
}

impl SiteAuthPolicy {
    fn merge_overlay(self, overlay: Self) -> Self {
        match overlay {
            Self::Default => self,
            explicit => explicit,
        }
    }
}

/// 按站点或路径组声明的跨站请求保护（CSRF）策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SiteCsrfPolicy {
    /// 沿用全进程默认无状态同源 CSRF 校验。
    #[default]
    Default,
    /// 豁免浏览器无状态 CSRF（适用于纯 HMAC 签名验签的入站 Webhook 域名）。
    Disabled,
    /// 允许第三方 iframe 内的 `cross-site` 写请求改由 `SessionPlugin` 校验同步器 `X-CSRF-Token` 令牌。
    SynchronizerToken,
}

/// 按站点或路径组声明的安全响应头、CSRF 与请求体上限覆写。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteSecurityPolicy {
    /// 追加到响应 `Content-Security-Policy` 的 `frame-ancestors` 允许来源列表。
    pub extra_frame_ancestors: Vec<String>,
    /// 本站点或路径组的 CSRF 校验策略。
    pub csrf: SiteCsrfPolicy,
    /// 本站点或路径组的请求体字节上限覆写；为 `None` 时沿用全局 `security.max_body_bytes`。
    pub max_body_bytes: Option<usize>,
}

impl SiteSecurityPolicy {
    fn merge_overlay(&self, overlay: &Self) -> Self {
        let mut ancestors = self.extra_frame_ancestors.clone();
        for origin in &overlay.extra_frame_ancestors {
            if !ancestors.contains(origin) {
                ancestors.push(origin.clone());
            }
        }
        let csrf = match overlay.csrf {
            SiteCsrfPolicy::Default => self.csrf,
            explicit => explicit,
        };
        Self {
            extra_frame_ancestors: ancestors,
            csrf,
            max_body_bytes: overlay.max_body_bytes.or(self.max_body_bytes),
        }
    }
}

/// 按站点或路径组声明的语言边界与词库域配置。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteLocalePolicy {
    pub default_locale: Option<String>,
    pub supported_locales: Vec<String>,
    /// 站点专属 i18n 词库域名称（对应 `[i18n.sites.<catalog>]`），未设置时直接使用全局词库。
    pub catalog: Option<String>,
}

impl SiteLocalePolicy {
    fn merge_overlay(&self, overlay: &Self) -> Self {
        Self {
            default_locale: overlay
                .default_locale
                .clone()
                .or_else(|| self.default_locale.clone()),
            supported_locales: if overlay.supported_locales.is_empty() {
                self.supported_locales.clone()
            } else {
                overlay.supported_locales.clone()
            },
            catalog: overlay.catalog.clone().or_else(|| self.catalog.clone()),
        }
    }
}

/// 按站点或路径组声明的模板命名空间与品牌错误页目录覆写。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteTemplatePolicy {
    /// 站点模板命名空间（对应 `[templates.sites.<namespace>]` 或 `TemplatesPlugin::with_site_*`）。
    pub namespace: Option<String>,
    /// 站点品牌错误页目录（相对于站点或基础模板根），优先于站点配置与全局错误页目录。
    pub error_pages: Option<String>,
}

impl SiteTemplatePolicy {
    /// 是否未声明任何模板覆写。
    pub fn is_empty(&self) -> bool {
        self.namespace.is_none() && self.error_pages.is_none()
    }

    /// 合并叠加更具体作用域的模板策略（显式字段优先，未声明字段继承父级）。
    pub fn merge_overlay(&self, overlay: &Self) -> Self {
        Self {
            namespace: overlay.namespace.clone().or_else(|| self.namespace.clone()),
            error_pages: overlay
                .error_pages
                .clone()
                .or_else(|| self.error_pages.clone()),
        }
    }
}

/// 站点与路径组策略声明：在前置 `SitePolicy` 阶段按 Host 与路径前缀合并并注入请求扩展，供后续全部管线阶段无锁消费。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SitePolicy {
    pub auth: SiteAuthPolicy,
    pub session: SiteSessionPolicy,
    pub security: SiteSecurityPolicy,
    pub locale: SiteLocalePolicy,
    pub template: SiteTemplatePolicy,
}

impl SitePolicy {
    /// 创建默认空策略（全部继承全局配置）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置本站点或路径组的认证准入策略（在 `AuthLayer` 中优先于进程全局 `PathPolicy`）。
    pub fn with_auth(mut self, auth: SiteAuthPolicy) -> Self {
        self.auth = auth;
        self
    }

    /// 标记为无状态跳过 Session 与 Cookie 认证，保证零 `Set-Cookie`。
    pub fn with_stateless_session(mut self) -> Self {
        self.session = SiteSessionPolicy::Stateless;
        self
    }

    /// 覆写本站点或路径组的会话 Cookie 属性。
    pub fn with_session_cookie(mut self, cookie: SiteSessionCookieOverride) -> Self {
        if !cookie.is_empty() {
            self.session = SiteSessionPolicy::Override(cookie);
        }
        self
    }

    /// 追加允许嵌入当前站点的 CSP `frame-ancestors` 来源白名单。
    pub fn with_frame_ancestors<I, S>(mut self, origins: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for origin in origins {
            let value = origin.into();
            if !value.is_empty() && !self.security.extra_frame_ancestors.contains(&value) {
                self.security.extra_frame_ancestors.push(value);
            }
        }
        self
    }

    /// 设置本站点或路径组的 CSRF 校验模式。
    pub fn with_csrf(mut self, csrf: SiteCsrfPolicy) -> Self {
        self.security.csrf = csrf;
        self
    }

    /// 覆写本站点或路径组的请求体字节上限（忽略 `0`）；未设置时沿用全局 `security.max_body_bytes`。
    pub fn with_max_body_bytes(mut self, bytes: usize) -> Self {
        if bytes > 0 {
            self.security.max_body_bytes = Some(bytes);
        }
        self
    }

    /// 设置本站点或路径组的默认与支持语言列表。
    pub fn with_locale<I, S>(mut self, default_locale: impl Into<String>, supported: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.locale.default_locale = Some(default_locale.into());
        self.locale.supported_locales = supported.into_iter().map(Into::into).collect();
        self
    }

    /// 设置本站点或路径组的专属 i18n 词库域名称（可与 [`SitePolicy::with_locale`] 组合使用）。
    pub fn with_locale_catalog(mut self, catalog: impl Into<String>) -> Self {
        let value = catalog.into();
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            self.locale.catalog = Some(trimmed.to_owned());
        }
        self
    }

    /// 设置本站点或路径组的模板命名空间。
    pub fn with_template_namespace(mut self, namespace: impl Into<String>) -> Self {
        let value = namespace.into();
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            self.template.namespace = Some(trimmed.to_owned());
        }
        self
    }

    /// 设置本站点或路径组的品牌错误页目录（相对于站点或基础模板根）。
    pub fn with_error_pages_dir(mut self, dir: impl Into<String>) -> Self {
        self.template.error_pages = Some(dir.into().trim().trim_matches('/').to_owned());
        self
    }

    /// 是否与全默认空策略等价。
    pub fn is_default(&self) -> bool {
        self.auth == SiteAuthPolicy::Default
            && self.session == SiteSessionPolicy::Default
            && self.security.extra_frame_ancestors.is_empty()
            && self.security.csrf == SiteCsrfPolicy::Default
            && self.security.max_body_bytes.is_none()
            && self.locale.default_locale.is_none()
            && self.locale.supported_locales.is_empty()
            && self.locale.catalog.is_none()
            && self.template.is_empty()
    }

    /// 合并叠加更具体作用域（如路由组叠加在 Host 策略之上）的策略。
    pub fn merge_overlay(&self, overlay: &Self) -> Self {
        Self {
            auth: self.auth.merge_overlay(overlay.auth),
            session: self.session.merge_overlay(&overlay.session),
            security: self.security.merge_overlay(&overlay.security),
            locale: self.locale.merge_overlay(&overlay.locale),
            template: self.template.merge_overlay(&overlay.template),
        }
    }

    /// 从请求扩展读取已解析的站点策略。
    pub fn from_extensions(extensions: &Extensions) -> Option<&Arc<Self>> {
        extensions.get::<Arc<Self>>()
    }

    /// 同时写入请求扩展与 [`kxed_core::RequestContext`] 附件，供中间件、Extractor 与 `AppCtxSite` 无锁共享。
    pub fn attach_to_extensions(extensions: &mut Extensions, policy: Arc<Self>) {
        if let Some(request) = extensions.get::<kxed_core::RequestContext>() {
            request.attach(policy.clone());
        }
        extensions.insert(policy);
    }
}

/// 在 [`kxed_core::AppCtx`] 上读取当前 HTTP 请求作用域内的 [`SitePolicy`] 扩展方法。
pub trait AppCtxSite {
    fn site_policy(&self) -> Option<Arc<SitePolicy>>;
}

impl AppCtxSite for kxed_core::AppCtx {
    fn site_policy(&self) -> Option<Arc<SitePolicy>> {
        self.request_attachment::<SitePolicy>()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for SitePolicy {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_extensions(&parts.extensions)
            .map(|policy| (**policy).clone())
            .unwrap_or_default())
    }
}
