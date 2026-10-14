use crate::{Session, SessionClass, SessionError};
use serde_json::Value;
use time::OffsetDateTime;
use tower_sessions::session::Record;
use tower_sessions::Expiry;

/// 认证方写入的保留 key；带此标记的 record 进入已登录池。应用数据不能使用 `kxed.session.` 前缀。
pub const AUTHENTICATED_KEY: &str = "kxed.session.authenticated";

/// 持久期限的到期 unix 秒；见 [`persist_until`]。
pub const PERSIST_UNTIL_KEY: &str = "kxed.session.persist_until";

/// 让本 session 的 record 与 cookie 存活到 `until`，之后修改并保存的请求也不按 `session.expiry` 缩短；
/// 认证方在「记住我」登录时调用。session 被清空或 flush 后回到缺省期限。
pub async fn persist_until(session: &Session, until: OffsetDateTime) -> Result<(), SessionError> {
    session
        .insert_value(PERSIST_UNTIL_KEY, Value::from(until.unix_timestamp()))
        .await?;
    session.set_expiry(Some(Expiry::AtDateTime(until)));
    Ok(())
}

/// tower-sessions 每个请求按 layer 的缺省期限重建 session，响应期保存前要按标记恢复持久期限。
/// 只在本次会保存（已修改或 `always_save`）或要重发 cookie 时读标记，其余请求不多读一次存储。
pub(crate) async fn restore_persistence(session: &tower_sessions::Session, saving: bool) {
    if !session.is_modified() && !saving {
        return;
    }
    let until = session
        .get_value(PERSIST_UNTIL_KEY)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.as_i64())
        .and_then(|at| OffsetDateTime::from_unix_timestamp(at).ok())
        .filter(|at| *at > OffsetDateTime::now_utc());
    if let Some(until) = until {
        session.set_expiry(Some(Expiry::AtDateTime(until)));
    }
}

/// 认证方在同一 session 上确认登录后调用，下一次保存起 record 按已登录记录存放。
pub async fn mark_authenticated(session: &Session) -> Result<(), SessionError> {
    session
        .insert_value(AUTHENTICATED_KEY, Value::Bool(true))
        .await?;
    Ok(())
}

/// 该 session 上不再有任何登录时调用，record 回到匿名池并受匿名存活上限约束。
pub async fn clear_authenticated(session: &Session) -> Result<(), SessionError> {
    session.remove_value(AUTHENTICATED_KEY).await?;
    Ok(())
}

pub async fn is_authenticated(session: &Session) -> Result<bool, SessionError> {
    Ok(session.get_value(AUTHENTICATED_KEY).await? == Some(Value::Bool(true)))
}

impl SessionClass {
    pub fn of(record: &Record) -> Self {
        if record.data.get(AUTHENTICATED_KEY) == Some(&Value::Bool(true)) {
            Self::Authenticated
        } else {
            Self::Anonymous
        }
    }
}
