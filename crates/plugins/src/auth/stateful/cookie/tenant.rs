use super::super::issuance::Issuance;
use super::super::AuthStore;
use super::cookie_store_failed;
use crate::auth::{AuthError, AuthKind, AuthSessionInfo, AuthSessions, LoginOptions};
use crate::session::Session;

impl AuthSessions {
    /// 原子切换当前会话所属的 `tenant`：轮换会话 ID 并以剩余寿命和原选项替换存储记录。
    pub async fn change_session_tenant(
        &self,
        session: &Session,
        tenant: Option<String>,
    ) -> Result<AuthSessionInfo, AuthError> {
        let binding = self.binding()?;
        let mut record = self
            .session_record(session)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let current = record.info.id.clone();
        record.principal.tenant = tenant;
        let lifetime = record
            .info
            .expires_at
            .checked_sub(super::now()?)
            .filter(|value| *value > 0)
            .ok_or(AuthError::Unauthorized)? as u64;
        let options = LoginOptions {
            device: record.info.device,
            abilities: record.info.abilities,
            lifetime_secs: Some(lifetime),
            idle_secs: Some(record.info.idle_secs.min(lifetime)),
            remember: record.info.remember,
            ip: record.info.ip,
            user_agent: record.info.user_agent,
            amr: record.info.amr,
            ..LoginOptions::default()
        };
        let mut replacement = self.prepare(record.principal, AuthKind::Session, &options)?;
        if !self.is_principal_valid(&replacement).await? {
            return Err(AuthError::Unauthorized);
        }
        session
            .remove_value(&binding.key)
            .await
            .map_err(cookie_store_failed)?;
        let mut issuance = Issuance::new(self, &replacement).with_cookie(session);
        let result = async {
            self.bind(session, &mut replacement).await?;
            let info = replacement.info.clone();
            // 原记录与新记录在存储的同一账户串行化内互换，原记录已被并发撤销时不签发新记录。
            let audit = self.audit(Some(&replacement.principal))?;
            issuance.writing();
            if !self.store.replace(&current, replacement, &audit).await? {
                return Err(AuthError::Unauthorized);
            }
            self.attach(session, &info.id).await?;
            Ok(info)
        }
        .await;
        issuance.settle(&result).await;
        result
    }
}
