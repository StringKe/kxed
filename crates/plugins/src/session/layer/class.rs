use crate::session::{Session, SessionClass, SessionError};
use serde_json::Value;
use time::OffsetDateTime;
use tower_sessions_core::Expiry;
use tower_sessions_core::session::Record;

/// 标记会话处于已登录状态的保留字段名；业务数据请勿使用 `kxed.session.` 前缀。
pub const AUTHENTICATED_KEY: &str = "kxed.session.authenticated";

/// 记录会话持久期限到期 Unix 秒数的保留字段名，参见 [`persist_until`]。
pub const PERSIST_UNTIL_KEY: &str = "kxed.session.persist_until";

/// 将会话记录与 Cookie 的固定到期时刻设为 `until`，并在后续请求写回时保持该期限不被默认 `session.expiry` 覆盖。
/// 会话执行 [`Session::clear`] 或 [`Session::flush`] 后自动恢复默认期限。
pub async fn persist_until(session: &Session, until: OffsetDateTime) -> Result<(), SessionError> {
    session
        .insert_value(PERSIST_UNTIL_KEY, Value::from(until.unix_timestamp()))
        .await?;
    session.set_expiry(Some(Expiry::AtDateTime(until)));
    Ok(())
}

/// 仅在会话将被保存或需重签 Cookie 时恢复 [`PERSIST_UNTIL_KEY`] 记录的到期时刻，避免只读请求额外访问存储。
pub(crate) async fn restore_persistence(session: &tower_sessions_core::Session, saving: bool) {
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

/// 已认证的 `OnInactivity` 会话在剩余时间不超过一半时自动滑动续期，避免每次请求写存储或写 Cookie。
pub(crate) async fn maybe_renew_inactivity(
    session: &tower_sessions_core::Session,
    loaded: crate::session::store::LoadedSession,
    default_expiry: Expiry,
    always_save: bool,
) -> bool {
    if !loaded.authenticated || session.is_modified() || always_save || session.id().is_none() {
        return false;
    }
    let Expiry::OnInactivity(inactivity) = session.expiry().unwrap_or(default_expiry) else {
        return false;
    };
    let Some(expiry_date) = loaded.expiry_date else {
        return false;
    };
    if inactivity <= time::Duration::ZERO {
        return false;
    }
    let now = OffsetDateTime::from(kxed_core::clock::now());
    let remaining = expiry_date - now;
    if remaining * 2 > inactivity {
        return false;
    }
    let has_persist_until = session
        .get_value(PERSIST_UNTIL_KEY)
        .await
        .ok()
        .flatten()
        .is_some();
    if has_persist_until {
        return false;
    }
    session.save().await.is_ok()
}

/// 标记当前会话已通过身份认证，后续保存时进入已登录容量池并使用完整会话期限。
pub async fn mark_authenticated(session: &Session) -> Result<(), SessionError> {
    session
        .insert_value(AUTHENTICATED_KEY, Value::Bool(true))
        .await?;
    Ok(())
}

/// 清除当前会话的已登录标记，后续保存时归入匿名池并受 `session.anonymous.ttl` 存活上限约束。
pub async fn clear_authenticated(session: &Session) -> Result<(), SessionError> {
    session.remove_value(AUTHENTICATED_KEY).await?;
    Ok(())
}

/// 判断当前会话是否带有 [`mark_authenticated`] 写入的已登录标记。
pub async fn is_authenticated(session: &Session) -> Result<bool, SessionError> {
    Ok(session.get_value(AUTHENTICATED_KEY).await? == Some(Value::Bool(true)))
}

impl SessionClass {
    /// 根据记录是否包含有效的 [`AUTHENTICATED_KEY`] 标记判定所属分池。
    pub fn of(record: &Record) -> Self {
        if record.data.get(AUTHENTICATED_KEY) == Some(&Value::Bool(true)) {
            Self::Authenticated
        } else {
            Self::Anonymous
        }
    }
}
