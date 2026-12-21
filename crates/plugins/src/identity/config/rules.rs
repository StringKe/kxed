//! 标识规则与账号删除 3 档再注册策略定义。

use crate::identity::config::ScopeRule;
use serde::{Deserialize, Serialize};

/// 账号删除后的再注册策略（全局默认 + 按 `identity_type` 独立覆盖）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ReRegistrationPolicy {
    /// 永久禁止同一标识再次注册。
    Forbid,
    /// 满冷静期后仅允许通过原身份验证恢复原 `user_id`，禁止新建第二账号。
    ReopenOriginalAfterCooldown { cooldown_days: u64 },
    /// 允许再次注册为全新 `user_id`（`0` = 删后立即可重注，`>0` = 满冷静期释放锁并保留历史盲索引）。
    AllowNewAccount { cooldown_days: u64 },
}

impl Default for ReRegistrationPolicy {
    fn default() -> Self {
        Self::ReopenOriginalAfterCooldown { cooldown_days: 30 }
    }
}

/// 账号删除执行模式：匿名化注销（保留 `users` 行供财务/统计关联）或软删除。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteMode {
    #[default]
    EraseAnonymize,
    SoftDelete,
}

/// 单个 `identity_type` 的准入、作用域、单绑槽位与再注册规则。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityRule {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub scope: ScopeRule,
    /// 是否限制同一用户在同一类型下同时仅有一个生效标识（启用时写入 `active_slot_key`）。
    #[serde(default = "default_true")]
    pub single_active_per_user: bool,
    #[serde(default)]
    pub require_verify_on_signup: bool,
    #[serde(default)]
    pub auto_link_verified_oauth_email: bool,
    #[serde(default)]
    pub re_registration: Option<ReRegistrationPolicy>,
}

fn default_true() -> bool {
    true
}

impl IdentityRule {
    pub fn username_default() -> Self {
        Self {
            enabled: true,
            scope: ScopeRule::Global,
            single_active_per_user: true,
            require_verify_on_signup: false,
            auto_link_verified_oauth_email: false,
            re_registration: Some(ReRegistrationPolicy::Forbid),
        }
    }

    pub fn email_default() -> Self {
        Self {
            enabled: true,
            scope: ScopeRule::Global,
            single_active_per_user: true,
            require_verify_on_signup: false,
            auto_link_verified_oauth_email: true,
            re_registration: None,
        }
    }

    pub fn phone_default() -> Self {
        Self {
            enabled: true,
            scope: ScopeRule::ByRealm,
            single_active_per_user: true,
            require_verify_on_signup: true,
            auto_link_verified_oauth_email: false,
            re_registration: None,
        }
    }

    pub fn employee_no_default() -> Self {
        Self {
            enabled: true,
            scope: ScopeRule::ByRealm,
            single_active_per_user: true,
            require_verify_on_signup: false,
            auto_link_verified_oauth_email: false,
            re_registration: None,
        }
    }
}
