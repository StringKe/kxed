//! 登录时透明重算与当前 `auth.password.hash_*` 参数不一致的密码哈希。

use super::{PasswordVerifier, PasswordVerifyError};
use argon2::{Params, PasswordHash};
use kxed_core::SecretString;

/// [`PasswordVerifier::verify_and_upgrade`] 的校验结论。
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasswordCheck {
    /// 密码不匹配，或目标账户不存在。
    Invalid,
    /// 密码匹配且已存储哈希与当前配置参数一致。
    Valid,
    /// 密码匹配但已存储哈希参数与当前配置不同；携带重算的新哈希，调用方以原哈希为 CAS 条件写回账户行。
    Rehashed(String),
}

impl PasswordCheck {
    /// 判断密码是否校验通过（`Valid` 或 `Rehashed` 均返回 `true`）。
    pub fn is_valid(&self) -> bool {
        !matches!(self, Self::Invalid)
    }
}

impl PasswordVerifier {
    /// 校验登录密码并在参数变更时透明产出新哈希：账户不存在时传 `None` 执行等成本占位运算并返回 `Invalid`；参数不同时重算返回 [`PasswordCheck::Rehashed`]，重算时若并发槽满或正在停机则仅记录告警并返回 `Valid`。
    pub async fn verify_and_upgrade(
        &self,
        password: SecretString,
        encoded_hash: Option<String>,
    ) -> Result<PasswordCheck, PasswordVerifyError> {
        let stale = encoded_hash
            .as_deref()
            .is_some_and(|hash| stale(hash, self.hash_params()));
        if !self
            .verify_or_placeholder(password.clone(), encoded_hash)
            .await?
        {
            return Ok(PasswordCheck::Invalid);
        }
        if !stale {
            return Ok(PasswordCheck::Valid);
        }
        match self.hash(password).await {
            Ok(hash) => Ok(PasswordCheck::Rehashed(hash)),
            Err(error) => {
                tracing::warn!(%error, "password hash upgrade is deferred to the next login");
                Ok(PasswordCheck::Valid)
            }
        }
    }
}

/// 调高或调低参数均触发重算，使全部活跃账户收敛至当前配置的唯一参数。
fn stale(encoded_hash: &str, current: &Params) -> bool {
    let Ok(parsed) = PasswordHash::new(encoded_hash) else {
        return false;
    };
    Params::try_from(&parsed).is_ok_and(|stored| {
        stored.m_cost() != current.m_cost()
            || stored.t_cost() != current.t_cost()
            || stored.p_cost() != current.p_cost()
    })
}
