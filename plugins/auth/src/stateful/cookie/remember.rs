use super::cookie_store_failed;
use crate::{AuthError, UnavailableCause};
use kxed_plugin_session::tower_sessions::cookie::time::OffsetDateTime;
use kxed_plugin_session::{persist_until, Session};

/// 「记住我」的 cookie 与 session record 存活到认证记录的到期时刻，浏览器关闭后仍带着它回来；
/// 到期、登出、撤销或安全戳变化时，认证记录先失效，cookie 留着也认证不了。
pub(super) async fn persist(session: &Session, expires_at: i64) -> Result<(), AuthError> {
    let until = OffsetDateTime::from_unix_timestamp(expires_at)
        .map_err(|_| AuthError::unavailable(UnavailableCause::Clock))?;
    persist_until(session, until)
        .await
        .map_err(cookie_store_failed)
}
