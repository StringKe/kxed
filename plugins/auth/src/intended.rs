//! 登录后回原页，对应 Laravel 的 `redirect()->intended()`：登录页把认证层带来的 `return_to` 校验后存进 session，
//! 登录 POST 在 `AuthSessions::login` 之后取出并删除。登录会清空 session 里的匿名数据，这个 key 是唯一随登录保留的一项。

use kxed_plugin_session::{Session, SessionError};

/// 存放校验过的原地址的 session key。
pub const INTENDED_SESSION_KEY: &str = "kxed.auth.intended";

/// 经 [`kxed_core::local_return_path`] 校验后存下 `return_to`，返回是否存下；不合格的地址同时删掉旧值，
/// 登录后不会回到上一次留下的页面。
pub async fn remember_intended(session: &Session, return_to: &str) -> Result<bool, SessionError> {
    let accepted = kxed_core::local_return_path(return_to);
    match accepted {
        Some(path) => session.insert(INTENDED_SESSION_KEY, path).await?,
        None => {
            session.remove_value(INTENDED_SESSION_KEY).await?;
        }
    }
    session.save().await?;
    Ok(accepted.is_some())
}

/// 取出并删除存下的原地址，只用一次；没有时为 `None`，调用方回落到缺省页。
pub async fn take_intended(session: &Session) -> Result<Option<String>, SessionError> {
    let intended = session.remove::<String>(INTENDED_SESSION_KEY).await?;
    if intended.is_some() {
        session.save().await?;
    }
    Ok(intended)
}
