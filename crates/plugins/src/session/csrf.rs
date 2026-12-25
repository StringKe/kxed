//! 同步器令牌（Synchronizer Token）CSRF 防护：将随机令牌存入会话，并对表单字段或 `X-CSRF-Token` 请求头执行常数时间比对。
//! 登录轮换会话并清空匿名数据时令牌同步失效，登录前打开的页面须重新获取新令牌。

use crate::session::Session;
use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::request::Parts;
use subtle::ConstantTimeEq;

/// CSRF 令牌在会话记录中的存储键名。
pub const CSRF_SESSION_KEY: &str = "kxed.csrf";
/// [`RequireCsrfHeader`] 读取的 HTTP 请求头名称。
pub const CSRF_HEADER: &str = "x-csrf-token";
const TOKEN_LEN: usize = 64;

/// 同步器令牌生成与校验的错误类型。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CsrfError {
    /// 令牌缺失、格式非法或与当前会话令牌不匹配，映射为 403 `csrf_token_mismatch`。
    Rejected,
    /// 会话存储或系统随机源不可用，映射为 503 `csrf_unavailable`。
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
            Self::Rejected => "csrf_token_mismatch",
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
        kxed_core::call_failure_error_of(&error, status)
    }
}

/// 获取当前会话的 64 位十六进制 CSRF 令牌；尚未生成时创建并写入会话，同一会话内重复调用返回相同令牌。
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

/// 以常数时间校验客户端提交的令牌 `submitted` 是否与当前会话一致；会话内无令牌时直接拒绝。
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

/// 提取或初始化当前会话 CSRF 令牌的 Axum 提取器，供服务端模板渲染或前端脚本读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsrfToken(pub String);

impl<S: Send + Sync> FromRequestParts<S> for CsrfToken {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        Ok(Self(
            csrf_token(&Session::from_extensions(&parts.extensions)?).await?,
        ))
    }
}

/// 校验请求头 `X-CSRF-Token` 与当前会话令牌一致的 Axum 前置提取器。
#[derive(Clone, Copy, Debug)]
pub struct RequireCsrfHeader;

impl<S: Send + Sync> FromRequestParts<S> for RequireCsrfHeader {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let session = Session::from_extensions(&parts.extensions)?;
        let submitted = parts
            .headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .ok_or(CsrfError::Rejected)?;
        verify_csrf(&session, submitted).await?;
        Ok(Self)
    }
}
