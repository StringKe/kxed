//! 登录时把按旧参数生成的哈希升级到当前 `auth.password.hash_*`，对应 Laravel 的 rehash_on_login。

use crate::{PasswordVerifier, PasswordVerifyError};
use argon2::{Params, PasswordHash};
use kxed_core::SecretString;

/// [`PasswordVerifier::verify_and_upgrade`] 的结论。
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasswordCheck {
    /// 密码不符，或账户不存在。
    Invalid,
    /// 密码正确，存储的哈希已经是当前参数。
    Valid,
    /// 密码正确、存储的哈希参数过时；内含按当前参数生成的新哈希，应用以旧哈希为条件写回账户行。
    Rehashed(String),
}

impl PasswordCheck {
    /// 只回答密码对不对，丢掉 `Rehashed` 的新哈希；账户存在表里时 match 三种结果，以旧哈希为条件写回新哈希。
    pub fn is_valid(&self) -> bool {
        !matches!(self, Self::Invalid)
    }
}

impl PasswordVerifier {
    /// 登录校验密码：账户不存在传 `None`，做一次同成本的占位运算并返回 `Invalid`，耗时与报错不透露账户是否存在。
    /// 密码正确且存储哈希的 m、t、p 与当前 `hash_*` 不同时再生成一次新哈希，返回 [`PasswordCheck::Rehashed`]；
    /// 生成新哈希时名额已满或正在停机只记 warn 并返回 `Valid`，这次登录照常成立，下次登录再升级。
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

/// 调低参数同样算过时：当前参数只有一个，写回后全部账户收敛到同一成本。解析失败交给校验去拒绝。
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
