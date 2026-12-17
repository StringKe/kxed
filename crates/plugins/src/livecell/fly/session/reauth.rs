//! `prompt=login` 强制重新认证标记的写入、租户切会话重绑与一次性消费。

use super::{FlyAccounts, REAUTH_COMPLETED_KEY, REAUTH_PENDING_KEY};
use crate::session::Session;
use kxed_livecell::fly::account::AccountError;
use serde::{Deserialize, Serialize};

const REAUTH_PENDING_TTL_SECS: i64 = 600;
const REAUTH_COMPLETED_TTL_SECS: i64 = 120;

#[derive(Deserialize, Serialize)]
pub(super) struct PendingReauth {
    pub expires_at: i64,
}

#[derive(Deserialize, Serialize)]
pub(super) struct CompletedReauth {
    pub sid: String,
    pub expires_at: i64,
}

impl FlyAccounts {
    /// 标记当前浏览器会话进入 `prompt=login` 强制重新认证流程。
    pub(in crate::livecell::fly) async fn mark_reauth_pending(
        &self,
        session: &Session,
    ) -> Result<(), AccountError> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        session
            .insert(
                REAUTH_PENDING_KEY,
                PendingReauth {
                    expires_at: now.saturating_add(REAUTH_PENDING_TTL_SECS),
                },
            )
            .await
            .map_err(|_| AccountError::Unavailable)?;
        session
            .save()
            .await
            .map_err(|_| AccountError::Unavailable)?;
        Ok(())
    }

    pub(super) async fn has_pending_reauth(
        &self,
        session: &Session,
        now: i64,
    ) -> Result<bool, AccountError> {
        Ok(session
            .get::<PendingReauth>(REAUTH_PENDING_KEY)
            .await
            .map_err(|_| AccountError::Unavailable)?
            .is_some_and(|pending| pending.expires_at >= now))
    }

    pub(super) async fn mark_reauth_completed(&self, session: &Session, sid: &str, now: i64) {
        let _ = session
            .insert(
                REAUTH_COMPLETED_KEY,
                CompletedReauth {
                    sid: sid.to_owned(),
                    expires_at: now.saturating_add(REAUTH_COMPLETED_TTL_SECS),
                },
            )
            .await;
        let _ = session.save().await;
    }

    /// 会话在登录落点自动切租户并轮换 `sid` 时，同步把尚未消费的重新认证完成标记重绑到新 `sid`。
    pub(in crate::livecell::fly) async fn rebind_reauth_completed(
        &self,
        session: &Session,
        new_sid: &str,
    ) {
        let Ok(Some(mut completed)) = session.get::<CompletedReauth>(REAUTH_COMPLETED_KEY).await
        else {
            return;
        };
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if completed.expires_at < now {
            return;
        }
        completed.sid = new_sid.to_owned();
        let _ = session.insert(REAUTH_COMPLETED_KEY, completed).await;
        let _ = session.save().await;
    }

    /// 原子消费一次性重新认证完成标记；仅当标记未过期且绑定到当前会话 `sid` 时返回匹配会话 ID。
    pub async fn take_reauth_completed(&self, session: &Session, sid: &str) -> Option<String> {
        let Ok(Some(completed)) = session
            .remove::<CompletedReauth>(REAUTH_COMPLETED_KEY)
            .await
        else {
            return None;
        };
        let _ = session.save().await;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        (completed.sid == sid && completed.expires_at >= now).then_some(completed.sid)
    }
}
