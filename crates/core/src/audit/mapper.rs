//! 审计操作者类型归一化器：将各类 Cedar 实体类型与 guard 名称稳定收敛为
//! `'employee' | 'end_user' | 'app' | NULL`，避免不同插件在 `*_by_type` 列混写异构字符串。

use super::{Actor, ActorIdKind, ActorIdValue, AuditError};
use crate::plugin::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// 审计表 `*_by_type` 列的规范封闭枚举值；系统/匿名操作在可空审计列中对应 SQL `NULL`。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalAuditActorKind {
    /// 后台员工、管理员或运营人员。
    Employee,
    /// 前台终端用户、会员或客户。
    EndUser,
    /// 应用、服务主体、机器令牌或外部集成方。
    App,
}

impl CanonicalAuditActorKind {
    /// 返回写入 `*_by_type` 列的稳定小写枚举值。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Employee => "employee",
            Self::EndUser => "end_user",
            Self::App => "app",
        }
    }

    /// 解析规范小写枚举值。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "employee" => Some(Self::Employee),
            "end_user" => Some(Self::EndUser),
            "app" => Some(Self::App),
            _ => None,
        }
    }
}

impl fmt::Display for CanonicalAuditActorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// 经 [`AuditActorMapper`] 归一化后可直接写入可空审计列的 `(actor_type, actor_id)` 对。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedAuditActor {
    /// `'employee' | 'end_user' | 'app'` 或 `None`（写入 SQL `NULL`）。
    pub actor_type: Option<&'static str>,
    /// 非零主体 ID，或 `None`（系统/匿名操作写入 SQL `NULL`）。
    pub actor_id: Option<ActorIdValue>,
}

/// 将 [`Actor`] 或原始实体类型字符串稳定映射为 [`CanonicalAuditActorKind`]（或 `None` / SQL `NULL`）。
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct AuditActorMapper {
    overrides: HashMap<String, Option<CanonicalAuditActorKind>>,
    fallback: Option<CanonicalAuditActorKind>,
}

impl AuditActorMapper {
    /// 构造带默认全仓归一化规则的映射器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记单条显式覆盖规则（不区分大小写，匹配原始全名或去掉命名空间后的末段名）。
    #[must_use]
    pub fn with_mapping(
        mut self,
        raw_type: impl Into<String>,
        target: Option<CanonicalAuditActorKind>,
    ) -> Self {
        let key = raw_type.into().trim().to_ascii_lowercase();
        if !key.is_empty() {
            self.overrides.insert(key, target);
        }
        self
    }

    /// 配置未命中显式覆盖与内置词表时的兜底分类（默认 `None`，即宁落 `NULL` 不混写脏值）。
    #[must_use]
    pub fn with_fallback(mut self, fallback: Option<CanonicalAuditActorKind>) -> Self {
        self.fallback = fallback;
        self
    }

    /// 将原始实体类型或 guard 名称归一化为 `'employee' | 'end_user' | 'app'` 或 `None`。
    pub fn map_actor_type(&self, raw_type: &str) -> Option<CanonicalAuditActorKind> {
        let trimmed = raw_type.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower_full = trimmed.to_ascii_lowercase();
        if let Some(mapped) = self.overrides.get(&lower_full) {
            return *mapped;
        }
        let leaf = trimmed.rsplit("::").next().unwrap_or(trimmed);
        let lower_leaf = leaf.to_ascii_lowercase();
        if let Some(mapped) = self.overrides.get(&lower_leaf) {
            return *mapped;
        }
        default_canonical_kind(&lower_leaf, self.fallback)
    }

    /// 按有效操作者映射 [`Actor`]：存在 `impersonator` 时取真实操作者类型，与 [`Actor::effective_stamp`] 一致。
    pub fn map_actor(&self, actor: &Actor) -> Option<CanonicalAuditActorKind> {
        let raw_type = actor
            .impersonator()
            .map(|imp| imp.entity_type())
            .unwrap_or_else(|| actor.actor_type());
        self.map_actor_type(raw_type)
    }

    /// 返回归一化后的静态字符串（`'employee' | 'end_user' | 'app'`）或 `None`（SQL `NULL`）。
    pub fn map_to_str(&self, actor: &Actor) -> Option<&'static str> {
        self.map_actor(actor).map(CanonicalAuditActorKind::as_str)
    }

    /// 将 [`Actor`] 转为适合可空审计列的 `(actor_type, actor_id)`：
    /// 存在模拟者时记录真实操作者；系统/无主体 ID 操作或映射到 `None` 时 `actor_type` 对应 `NULL`。
    pub fn map_stamp(
        &self,
        actor: &Actor,
        kind: ActorIdKind,
    ) -> Result<MappedAuditActor, AuditError> {
        let actor_type = self.map_to_str(actor);
        let effective = if let Some(impersonator) = actor.impersonator() {
            Actor::from_principal(impersonator)?
        } else {
            actor.clone()
        };
        let actor_id = match effective.id() {
            Some(subject) => Some(kind.parse(subject)?),
            None => None,
        };
        let normalized_type = if actor_id.is_none() { None } else { actor_type };
        Ok(MappedAuditActor {
            actor_type: normalized_type,
            actor_id,
        })
    }

    /// 从 [`AppState`] 读取全局安装的 [`AuditActorMapper`]；未安装时返回默认实例。
    pub fn from_state(state: &AppState) -> Self {
        state
            .get::<Self>()
            .map(|mapper| (*mapper).clone())
            .unwrap_or_default()
    }
}

fn default_canonical_kind(
    lower_leaf: &str,
    fallback: Option<CanonicalAuditActorKind>,
) -> Option<CanonicalAuditActorKind> {
    match lower_leaf {
        "system" | "cron" | "scheduler" | "janitor" | "event" | "resident" | "migration"
        | "anonymous" | "guest" => None,
        "employee" | "staff" | "admin" | "admin_user" | "adminuser" | "operator" | "fly_admin"
        | "backoffice" | "console" => Some(CanonicalAuditActorKind::Employee),
        "end_user" | "enduser" | "user" | "member" | "customer" | "player" | "account"
        | "fly_user" | "web" => Some(CanonicalAuditActorKind::EndUser),
        "app" | "application" | "service" | "service_account" | "serviceaccount" | "bot"
        | "machine" | "api" | "api_key" | "apikey" | "pat" | "oauth_client" | "webhook" | "mcp"
        | "mcp_pat" | "client" => Some(CanonicalAuditActorKind::App),
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::PrincipalUid;

    #[test]
    fn default_mapper_normalizes_heterogeneous_actor_types_to_closed_set() {
        let mapper = AuditActorMapper::new();
        for raw in ["Employee", "App::AdminUser", "admin", "staff", "fly_admin"] {
            assert_eq!(
                mapper.map_actor_type(raw),
                Some(CanonicalAuditActorKind::Employee),
                "{raw}"
            );
        }
        for raw in ["end_user", "User", "App::Member", "customer", "fly_user"] {
            assert_eq!(
                mapper.map_actor_type(raw),
                Some(CanonicalAuditActorKind::EndUser),
                "{raw}"
            );
        }
        for raw in [
            "app",
            "Service",
            "ServiceAccount",
            "mcp_pat",
            "webhook",
            "oauth_client",
        ] {
            assert_eq!(
                mapper.map_actor_type(raw),
                Some(CanonicalAuditActorKind::App),
                "{raw}"
            );
        }
        for raw in [
            "",
            "system",
            "cron",
            "scheduler",
            "janitor",
            "guest",
            "UnknownCustom",
        ] {
            assert_eq!(mapper.map_actor_type(raw), None, "{raw}");
        }
    }

    #[test]
    fn mapper_supports_custom_overrides_impersonator_and_nullable_stamps() {
        let mapper = AuditActorMapper::new()
            .with_mapping("MerchantPortal", Some(CanonicalAuditActorKind::EndUser))
            .with_mapping("LegacyAdmin", Some(CanonicalAuditActorKind::Employee));

        let merchant = Actor::new("App::MerchantPortal", "1001").unwrap();
        let mapped = mapper.map_stamp(&merchant, ActorIdKind::BigInt).unwrap();
        assert_eq!(mapped.actor_type, Some("end_user"));
        assert_eq!(mapped.actor_id, Some(ActorIdValue::Int(1001)));

        // 模拟登录时审计落真实操作者（Employee），不把被模拟的 EndUser 当成操作人。
        let impersonated = Actor::new("User", "2002")
            .unwrap()
            .with_impersonator(PrincipalUid::new("LegacyAdmin", "7").unwrap());
        let imp_mapped = mapper
            .map_stamp(&impersonated, ActorIdKind::BigInt)
            .unwrap();
        assert_eq!(imp_mapped.actor_type, Some("employee"));
        assert_eq!(imp_mapped.actor_id, Some(ActorIdValue::Int(7)));

        // 系统/匿名操作无 ID 时一律落 (None, None) -> SQL NULL。
        let sys_mapped = mapper
            .map_stamp(&Actor::system(), ActorIdKind::BigInt)
            .unwrap();
        assert_eq!(sys_mapped.actor_type, None);
        assert_eq!(sys_mapped.actor_id, None);

        let anon_admin = Actor::anonymous("admin").unwrap();
        let anon_mapped = mapper.map_stamp(&anon_admin, ActorIdKind::BigInt).unwrap();
        assert_eq!(anon_mapped.actor_type, None);
        assert_eq!(anon_mapped.actor_id, None);
    }
}
