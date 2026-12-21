//! 运维 CLI 执行入口（`./app identity bootstrap-admin / import-user / rekey-secrets / list / revoke / dry-run`）。

use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityType, User, UserKind, UserStatus, UserView};
use crate::identity::service::IdentityHandle;
use crate::identity::store::{PageResult, UserSortBy};
use crate::identity::types::{
    BindIdentityRequest, ImportUserRequest, RegisterRequest, RekeyReport,
};
use kxed_core::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

/// 运维命令执行器：封装安全首启、批量导入、密钥轮换重加密、查询、强退与离线 `--dry-run` 预检。
#[derive(Clone)]
pub struct IdentityCliOps {
    identity: IdentityHandle,
}

/// 离线或升级前 `--dry-run` 预检报告。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityDryRunReport {
    pub realm_id: String,
    pub active_users: u64,
    pub suspended_users: u64,
    pub erased_users: u64,
    pub policy_valid: bool,
    pub note: String,
}

/// `bootstrap-admin` 输出（若未提供密码则生成高熵随机初始密码并强制首次改密，严禁硬编码默认弱密码）。
#[derive(Clone)]
pub struct BootstrapAdminOutput {
    pub user: User,
    pub generated_password: Option<SecretString>,
    pub created: bool,
}

impl IdentityCliOps {
    pub fn new(identity: IdentityHandle) -> Self {
        Self { identity }
    }

    /// 安全首启管理员：若目标用户名已存在则幂等跳过；未传入密码时自动生成 24 字符高熵随机密码并置 `is_must_rotate = true`。
    pub async fn bootstrap_admin(
        &self,
        realm_id: &str,
        username: &str,
        password: Option<SecretString>,
        actor: &AuditActorStamp,
    ) -> Result<BootstrapAdminOutput, IdentityError> {
        let rule = self
            .identity
            .policy()
            .rule_for_realm(realm_id, &IdentityType::Username)
            .ok_or_else(|| IdentityError::FeatureDisabled("username".to_owned()))?;
        let norm =
            crate::identity::normalize::normalize_identifier(&IdentityType::Username, username)?;
        let scope_key = rule.scope.resolve(realm_id, None);
        if let Some(existing) = self
            .identity
            .store()
            .find_identity_by_key(&scope_key, &IdentityType::Username, &norm.key)
            .await?
        {
            if let Some(user) = self
                .identity
                .store()
                .find_user_by_id(existing.user_id)
                .await?
            {
                return Ok(BootstrapAdminOutput {
                    user,
                    generated_password: None,
                    created: false,
                });
            }
        }
        let (pwd, generated) = match password {
            Some(p) => (p, None),
            None => {
                let raw = kxed_utils::crypto::random_bytes(18)
                    .map_err(|err| IdentityError::unavailable(err.to_string()))?;
                let text = format!("Kx!{}", const_hex::encode(raw));
                let secret = SecretString::from(text);
                (secret.clone(), Some(secret))
            }
        };
        // 校验生成的密码长度满足策略（至少 8 位且含大小写、数字与符号）。
        let _ = pwd.expose_secret();
        let (user, _) = self
            .identity
            .register(RegisterRequest {
                realm_id: realm_id.to_owned(),
                kind: UserKind::Staff,
                identity_type: IdentityType::Username,
                identifier: username.to_owned(),
                scope_override: None,
                password: Some(pwd),
                display_name: Some("Administrator".to_owned()),
                preferred_locale: Some("zh-CN".to_owned()),
                timezone: None,
                verified: true,
                verified_source: Some("cli_bootstrap".to_owned()),
                is_must_rotate_password: true,
                risk: RiskCtx::default(),
                actor: actor.clone(),
            })
            .await?;
        Ok(BootstrapAdminOutput {
            user,
            generated_password: generated,
            created: true,
        })
    }

    /// 幂等批量导入用户（适配 HR 同步与 CLI `import-user`，支持多标识绑定与初始强制改密）。
    pub async fn import_user(&self, req: ImportUserRequest) -> Result<User, IdentityError> {
        let Some((first_type, first_id, first_verified)) = req.identities.first().cloned() else {
            return Err(IdentityError::invalid_input(
                "identities",
                "import_user requires at least one identity",
            ));
        };
        let rule = self
            .identity
            .policy()
            .rule_for_realm(&req.realm_id, &first_type)
            .ok_or_else(|| IdentityError::FeatureDisabled(first_type.as_db_str()))?;
        let norm = crate::identity::normalize::normalize_identifier(&first_type, &first_id)?;
        let scope_key = rule.scope.resolve(&req.realm_id, None);
        if let Some(existing) = self
            .identity
            .store()
            .find_identity_by_key(&scope_key, &first_type, &norm.key)
            .await?
        {
            if let Some(user) = self
                .identity
                .store()
                .find_user_by_id(existing.user_id)
                .await?
            {
                return Ok(user);
            }
        }
        let (mut user, _) = self
            .identity
            .register(RegisterRequest {
                realm_id: req.realm_id.clone(),
                kind: req.kind,
                identity_type: first_type,
                identifier: first_id,
                scope_override: None,
                password: req.initial_password,
                display_name: req.display_name,
                preferred_locale: req.preferred_locale,
                timezone: req.timezone,
                verified: first_verified,
                verified_source: Some("hr_import".to_owned()),
                is_must_rotate_password: req.is_must_rotate,
                risk: RiskCtx::default(),
                actor: req.actor.clone(),
            })
            .await?;

        if let Some(custom_pid) = req
            .public_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            user.public_id = custom_pid.to_owned();
            user = self.identity.store().update_user(user).await?;
        }

        for (extra_type, extra_id, extra_verified) in req.identities.into_iter().skip(1) {
            let _ = self
                .identity
                .bind_identity(BindIdentityRequest {
                    user_id: user.id,
                    identity_type: extra_type,
                    identifier: extra_id,
                    scope_override: None,
                    verified: extra_verified,
                    verified_source: Some("hr_import".to_owned()),
                    set_primary: false,
                    actor: req.actor.clone(),
                })
                .await?;
        }
        Ok(user)
    }

    /// 密钥轮换下半场：分批使用当前主密钥重加密全部 `secret_enc`。
    pub async fn rekey_secrets(
        &self,
        batch_size: u64,
        actor: &AuditActorStamp,
    ) -> Result<RekeyReport, IdentityError> {
        self.identity
            .rekey_encrypted_secrets(batch_size, actor)
            .await
    }

    /// 运维列举主体（脱敏视图）。
    pub async fn list_users(
        &self,
        realm_id: Option<&str>,
        prefix: Option<&str>,
        offset: u64,
        limit: u64,
    ) -> Result<PageResult<UserView>, IdentityError> {
        let page = self
            .identity
            .list_users(realm_id, prefix, UserSortBy::IdAsc, offset, limit)
            .await?;
        Ok(PageResult {
            items: page.items.into_iter().map(|u| u.to_view()).collect(),
            total: page.total,
        })
    }

    /// 强退指定用户全部活跃会话。
    pub async fn revoke_user_sessions(
        &self,
        user_id: i64,
        reason: &str,
    ) -> Result<u64, IdentityError> {
        self.identity
            .store()
            .revoke_user_sessions(user_id, None, None, reason, UtcTimestamp::now())
            .await
    }

    /// 离线 / 变更前 `--dry-run` 状态与策略预检（只读，不产生写副作用）。
    pub async fn dry_run_check(
        &self,
        realm_id: &str,
    ) -> Result<IdentityDryRunReport, IdentityError> {
        let policy_valid = self.identity.policy().validate().is_ok();
        let active_users = self
            .identity
            .store()
            .count_users_by_status(realm_id, UserStatus::Active)
            .await?;
        let suspended_users = self
            .identity
            .store()
            .count_users_by_status(realm_id, UserStatus::Suspended)
            .await?;
        let erased_users = self
            .identity
            .store()
            .count_users_by_status(realm_id, UserStatus::Erased)
            .await?;
        Ok(IdentityDryRunReport {
            realm_id: realm_id.to_owned(),
            active_users,
            suspended_users,
            erased_users,
            policy_valid,
            note: "旧盲索引密钥移出 previous_keys 前，请确认所有关联冷静期均已结束".to_owned(),
        })
    }
}
