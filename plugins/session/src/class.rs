use crate::{Session, SessionClass, SessionError};
use serde_json::Value;
use tower_sessions::session::Record;

/// 认证方写入的保留 key；带此标记的 record 进入已登录池。应用数据不能使用 `kxed.session.` 前缀。
pub const AUTHENTICATED_KEY: &str = "kxed.session.authenticated";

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
