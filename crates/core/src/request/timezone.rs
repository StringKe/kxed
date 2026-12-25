//! 请求级 IANA 时区提取器与错误定义。
//! 优先级：`RequestContext::timezone()` -> `Extensions` -> 请求头 `X-Timezone` / `Time-Zone` -> `"UTC"`。

use super::RequestContext;
use crate::http::extract::{FromRequestParts, OptionalFromRequestParts};
use crate::http::request::Parts;
use crate::http::{Extensions, HeaderMap};
use kxed_utils::time::{BusinessDay, normalize_iana_timezone};
use std::convert::Infallible;
use std::fmt;
use std::sync::Arc;

/// 客户端传递 IANA 时区的标准请求头名称。
pub const TIMEZONE_HEADER: &str = "x-timezone";
/// 备用时区请求头名称。
pub const ALT_TIMEZONE_HEADER: &str = "time-zone";
/// 未提供或非法时区时的默认 IANA 时区。
pub const DEFAULT_TIMEZONE: &str = "UTC";

/// 解析或设置请求 IANA 时区时的错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TimezoneError {
    /// 不是受支持的 IANA 时区名称。
    #[error("invalid IANA timezone `{0}`")]
    InvalidTimezone(String),
    /// 当前请求上下文的时区已设置，单次请求只允许绑定一次。
    #[error("request timezone has already been set")]
    AlreadySet,
}

/// [`RequestTimezone`] 的取值来源。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimezoneOrigin {
    /// 来自 [`RequestContext::set_timezone`]（例如认证主体 `preferred_timezone`）。
    RequestContext,
    /// 来自显式插入 HTTP `Extensions` 的 [`RequestTimezone`]。
    Extension,
    /// 来自请求头 `X-Timezone` 或 `Time-Zone`。
    Header,
    /// 无有效来源时回退为 `UTC`。
    Default,
}

impl RequestContext {
    /// 设置当前请求的规范化 IANA 时区（例如来自认证主体的 `preferred_timezone`，单次请求仅允许设置一次）。
    pub fn set_timezone(&self, iana: impl AsRef<str>) -> Result<(), TimezoneError> {
        let canonical = normalize_iana_timezone(iana.as_ref())
            .map_err(|_| TimezoneError::InvalidTimezone(iana.as_ref().to_owned()))?;
        self.0
            .timezone
            .set(Arc::from(canonical))
            .map_err(|_| TimezoneError::AlreadySet)
    }

    /// 读取当前请求上下文绑定的 IANA 时区名称；未设置时返回 `None`。
    pub fn timezone(&self) -> Option<&str> {
        self.0.timezone.get().map(AsRef::as_ref)
    }
}

/// 已校验规范化的请求 IANA 时区提取器。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestTimezone {
    iana: Arc<str>,
    origin: TimezoneOrigin,
}

impl RequestTimezone {
    /// 解析并校验 IANA 时区名（如 `"Asia/Dubai"`、`"America/New_York"`、`"UTC"`）。
    pub fn parse(iana: &str) -> Result<Self, TimezoneError> {
        let canonical = normalize_iana_timezone(iana)
            .map_err(|_| TimezoneError::InvalidTimezone(iana.to_owned()))?;
        Ok(Self {
            iana: Arc::from(canonical),
            origin: TimezoneOrigin::Extension,
        })
    }

    /// 构造默认 `"UTC"` 时区值。
    pub fn utc() -> Self {
        Self {
            iana: Arc::from(DEFAULT_TIMEZONE),
            origin: TimezoneOrigin::Default,
        }
    }

    /// 返回规范化后的 IANA 时区名称（如 `"Asia/Dubai"`、`"UTC"`）。
    pub fn as_str(&self) -> &str {
        &self.iana
    }

    /// 返回当前时区的解析来源。
    pub fn origin(&self) -> TimezoneOrigin {
        self.origin
    }

    /// 转换为该时区对应的 [`BusinessDay`] 计算器，用于日切、账期与报表统计。
    pub fn business_day(&self) -> BusinessDay {
        BusinessDay::parse(&self.iana).unwrap_or_else(|_| BusinessDay::utc())
    }

    /// 从 HTTP `Extensions` 读取已绑定的时区（仅检查 `RequestContext` 与显式 `RequestTimezone` 扩展）。
    pub fn from_extensions(extensions: &Extensions) -> Option<Self> {
        if let Some(iana) = extensions
            .get::<RequestContext>()
            .and_then(RequestContext::timezone)
        {
            return Some(Self {
                iana: Arc::from(iana),
                origin: TimezoneOrigin::RequestContext,
            });
        }
        extensions.get::<Self>().cloned()
    }

    /// 从请求头解析合法 IANA 时区（优先 `X-Timezone`，其次 `Time-Zone`）；非法值静默忽略。
    pub fn from_headers(headers: &HeaderMap) -> Option<Self> {
        for header_name in [TIMEZONE_HEADER, ALT_TIMEZONE_HEADER] {
            let Some(raw) = headers.get(header_name).and_then(|v| v.to_str().ok()) else {
                continue;
            };
            if let Ok(canonical) = normalize_iana_timezone(raw) {
                return Some(Self {
                    iana: Arc::from(canonical),
                    origin: TimezoneOrigin::Header,
                });
            }
        }
        None
    }

    /// 按完整优先级从请求头与扩展解析时区，全部缺失或非法时回退 `UTC`。
    pub fn from_parts(parts: &Parts) -> Self {
        Self::from_parts_explicit(parts).unwrap_or_else(Self::utc)
    }

    fn from_parts_explicit(parts: &Parts) -> Option<Self> {
        Self::from_extensions(&parts.extensions).or_else(|| Self::from_headers(&parts.headers))
    }
}

impl Default for RequestTimezone {
    fn default() -> Self {
        Self::utc()
    }
}

impl AsRef<str> for RequestTimezone {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for RequestTimezone {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestTimezone {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_parts(parts))
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for RequestTimezone {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(Self::from_parts_explicit(parts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Request;
    use crate::plugin::AppState;

    #[tokio::test]
    async fn timezone_extractor_follows_context_extension_header_and_utc_fallback() {
        // 无任何上下文和请求头时：必选回退 UTC，可选返回 None。
        let mut bare_parts = ::http::Request::new(()).into_parts().0;
        let extracted =
            <RequestTimezone as FromRequestParts<()>>::from_request_parts(&mut bare_parts, &())
                .await
                .unwrap();
        assert_eq!(extracted.as_str(), "UTC");
        assert_eq!(extracted.origin(), TimezoneOrigin::Default);
        assert_eq!(
            <RequestTimezone as OptionalFromRequestParts<()>>::from_request_parts(
                &mut bare_parts,
                &()
            )
            .await
            .unwrap(),
            None
        );

        // 非法请求头静默忽略，合法请求头采纳。
        let mut bad_header = Request::builder()
            .header(TIMEZONE_HEADER, "Mars/Olympus_Mons")
            .body(())
            .unwrap()
            .into_parts()
            .0;
        assert_eq!(RequestTimezone::from_parts(&bad_header).as_str(), "UTC");
        assert_eq!(
            <RequestTimezone as OptionalFromRequestParts<()>>::from_request_parts(
                &mut bad_header,
                &()
            )
            .await
            .unwrap(),
            None
        );

        let mut header_parts = Request::builder()
            .header(TIMEZONE_HEADER, "Asia/Dubai")
            .body(())
            .unwrap()
            .into_parts()
            .0;
        let from_header = RequestTimezone::from_parts(&header_parts);
        assert_eq!(from_header.as_str(), "Asia/Dubai");
        assert_eq!(from_header.origin(), TimezoneOrigin::Header);
        assert_eq!(from_header.business_day().iana_name(), Some("Asia/Dubai"));

        // RequestContext 绑定的用户偏好时区优先于请求头。
        let ctx = RequestContext::new("req-tz-1", AppState::default());
        assert_eq!(
            ctx.set_timezone("Not/A_Zone"),
            Err(TimezoneError::InvalidTimezone("Not/A_Zone".to_owned()))
        );
        ctx.set_timezone("America/New_York").unwrap();
        assert_eq!(ctx.set_timezone("UTC"), Err(TimezoneError::AlreadySet));
        assert_eq!(ctx.timezone(), Some("America/New_York"));

        header_parts.extensions.insert(ctx.clone());
        let from_ctx =
            <RequestTimezone as FromRequestParts<()>>::from_request_parts(&mut header_parts, &())
                .await
                .unwrap();
        assert_eq!(from_ctx.as_str(), "America/New_York");
        assert_eq!(from_ctx.origin(), TimezoneOrigin::RequestContext);

        // fork_detached 继承时区，fork_scoped_identity 换身份时不泄露原用户时区。
        let detached = ctx.fork_detached(AppState::default(), None);
        assert_eq!(detached.timezone(), Some("America/New_York"));
        let anon = ctx.fork_scoped_identity(AppState::default(), None);
        assert_eq!(anon.timezone(), None);
    }
}
