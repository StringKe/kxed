//! 给 JSON 两步登录用的账户存取：host adapter 把它们接到 auth plugin 的 `SecondFactorAccounts`，
//! TOTP 校验与失败计数在 auth 一侧，这里只读写 `fly_users` 与 `fly_recovery_codes`。

use super::login::{advance_step, consume_recovery};
use super::{unavailable, SeaOrmAccountService};
use crate::account::AccountError;
use sea_orm::EntityTrait;

/// 已启用的 TOTP：解密后的 20 字节密钥与最近一次成功的 step。
pub struct EnrolledTotp {
    pub secret: Vec<u8>,
    pub last_step: i64,
}

impl SeaOrmAccountService {
    /// 账户不存在或已停用时返回 `None`，签过戳的 challenge 因此作废。
    pub async fn security_stamp(&self, subject: &str) -> Result<Option<String>, AccountError> {
        Ok(self
            .find(subject)
            .await?
            .filter(|found| !found.disabled)
            .map(|found| found.stamp))
    }

    /// 账户没有启用 TOTP 时返回 `None`；密钥解不开按存储不可用处理。
    pub async fn enrolled_totp(&self, subject: &str) -> Result<Option<EnrolledTotp>, AccountError> {
        let Some(found) = self.find(subject).await? else {
            return Ok(None);
        };
        let Some(sealed) = found.totp_secret else {
            return Ok(None);
        };
        Ok(Some(EnrolledTotp {
            secret: self.open_secret(found.id, &sealed)?,
            last_step: found.totp_last_step,
        }))
    }

    /// 只在已存 step 早于 `step` 时写入并返回 `true`。
    pub async fn advance_totp_step(&self, subject: &str, step: i64) -> Result<bool, AccountError> {
        match subject_id(subject) {
            Some(id) => advance_step(&self.db, id, step).await,
            None => Ok(false),
        }
    }

    /// 删掉匹配的那一条已启用恢复码，删到才返回 `true`。
    pub async fn consume_recovery_code(
        &self,
        subject: &str,
        code: &str,
    ) -> Result<bool, AccountError> {
        match subject_id(subject) {
            Some(id) => consume_recovery(&self.db, id, code.trim()).await,
            None => Ok(false),
        }
    }

    async fn find(
        &self,
        subject: &str,
    ) -> Result<Option<super::tables::user::Model>, AccountError> {
        let Some(id) = subject_id(subject) else {
            return Ok(None);
        };
        super::tables::user::Entity::find_by_id(id)
            .one(&self.db)
            .await
            .map_err(unavailable)
    }
}

fn subject_id(subject: &str) -> Option<i64> {
    subject.parse().ok()
}
