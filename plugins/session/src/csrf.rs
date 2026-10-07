//! 同步器令牌（synchronizer token）式 CSRF 防护：token 存在 session 里，表单字段或 `X-CSRF-Token`
//! 头提交回来后按常数时间比较。登录会轮换 session 并清空匿名阶段的数据，token 随之作废：
//! 登录前渲染的表单在登录后提交会被拒绝，页面需要重新取 token。

use crate::Session;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use kxed_core::AppErr;
use subtle::ConstantTimeEq;

/// token 在 session 里的 key。
pub const CSRF_SESSION_KEY: &str = "kxed.csrf";
/// [`RequireCsrfHeader`] 读取的请求头。
pub const CSRF_HEADER: &str = "x-csrf-token";
/// 32 个随机字节的十六进制编码长度。
const TOKEN_LEN: usize = 64;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsrfError {
    /// 缺 token、长度不对或与 session 里的不一致，转成 403、错误码 `csrf_token`。
    Rejected,
    /// session 存储或系统随机源暂时不可用，转成 503、错误码 `csrf_unavailable`。
    Unavailable,
}

impl std::fmt::Display for CsrfError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Rejected => "CSRF token is missing or does not match",
            Self::Unavailable => "session store is unavailable",
        })
    }
}

impl std::error::Error for CsrfError {}

impl kxed_core::CallFailure for CsrfError {
    fn code(&self) -> &'static str {
        match self {
            Self::Rejected => "csrf_token",
            Self::Unavailable => "csrf_unavailable",
        }
    }

    fn class(&self) -> kxed_core::FailureClass {
        match self {
            Self::Rejected => kxed_core::FailureClass::Settled,
            Self::Unavailable => kxed_core::FailureClass::NotExecuted,
        }
    }
}

impl From<CsrfError> for AppErr {
    fn from(error: CsrfError) -> Self {
        let status = match error {
            CsrfError::Rejected => StatusCode::FORBIDDEN,
            CsrfError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
        kxed_core::app_err_of(&error, status)
    }
}

/// 返回本 session 的 token，没有时生成并写入；同一 session 内重复调用得到同一个值。
pub async fn csrf_token(session: &Session) -> Result<String, CsrfError> {
    if let Some(token) = session
        .get::<String>(CSRF_SESSION_KEY)
        .await
        .map_err(|_| CsrfError::Unavailable)?
    {
        return Ok(token);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| CsrfError::Unavailable)?;
    let token = const_hex::encode(bytes);
    session
        .insert(CSRF_SESSION_KEY, &token)
        .await
        .map_err(|_| CsrfError::Unavailable)?;
    Ok(token)
}

/// 校验提交的 token；session 里没有 token 时同样拒绝，不会顺手生成一个。
pub async fn verify_csrf(session: &Session, submitted: &str) -> Result<(), CsrfError> {
    let expected = session
        .get::<String>(CSRF_SESSION_KEY)
        .await
        .map_err(|_| CsrfError::Unavailable)?
        .ok_or(CsrfError::Rejected)?;
    if expected.len() != TOKEN_LEN
        || submitted.len() != TOKEN_LEN
        || !bool::from(expected.as_bytes().ct_eq(submitted.as_bytes()))
    {
        return Err(CsrfError::Rejected);
    }
    Ok(())
}

/// 提取本 session 的 token 用于渲染表单或交给前端脚本，需要 `SessionPlugin` 已装好 session 层。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsrfToken(pub String);

impl<S: Send + Sync> FromRequestParts<S> for CsrfToken {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        Ok(Self(csrf_token(&session(parts)?).await?))
    }
}

/// 要求 `X-CSRF-Token` 头与 session 里的 token 一致，用于脚本发起的写请求。
#[derive(Clone, Copy, Debug)]
pub struct RequireCsrfHeader;

impl<S: Send + Sync> FromRequestParts<S> for RequireCsrfHeader {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let session = session(parts)?;
        let submitted = parts
            .headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .ok_or(CsrfError::Rejected)?;
        verify_csrf(&session, submitted).await?;
        Ok(Self)
    }
}

#[track_caller]
fn session(parts: &Parts) -> Result<Session, AppErr> {
    parts.extensions.get::<Session>().cloned().ok_or_else(|| {
        AppErr::internal("SessionPlugin is not installed").with_code("state_missing")
    })
}
