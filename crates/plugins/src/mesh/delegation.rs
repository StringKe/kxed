//! 跨服务多级委托（`A -> B -> C`）原语与归属作用域校验：直接身份取自传输层 `peer_slug`，委托经 `MeshFrame.meta` 透传。
//! 默认仅允许 `verified_peer == owner_app`；跨服务代理须命中显式 [`MeshDelegationGrant`]，通配符 `*` 不隐式匹配保留公共归属。

use kxed_core::{AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use std::fmt;

/// `MeshFrame.meta` 中承载最终资产归属应用的键名。
pub const META_ON_BEHALF_OF: &str = "x-kxed-on-behalf-of";

/// `MeshFrame.meta` 中承载委托链路操作人 ID 的键名（用于审计留痕）。
pub const META_ACTOR_ID: &str = "x-kxed-actor-id";

/// [`MeshDelegationGrant::owner_app`] 通配符：匹配所有已登记的普通应用（不含保留公共归属）。
pub const WILDCARD_OWNER_APP: &str = "*";

/// 经 Mesh 传输层元数据（或兼容期请求体）传递的多级委托上下文。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshDelegation {
    /// 最终资产归属应用 slug；为空表示直调自有资源。
    pub on_behalf_of: Option<String>,
    /// 可选操作人 ID，用于多级委托链路的审计双留痕。
    pub actor_id: Option<i64>,
}

impl MeshDelegation {
    /// 构造带最终资产主与可选操作人 ID 的委托上下文。
    pub fn new(on_behalf_of: impl Into<String>, actor_id: Option<i64>) -> Self {
        Self {
            on_behalf_of: Some(on_behalf_of.into()),
            actor_id,
        }
    }

    /// 返回去除首尾空白且非空的 `on_behalf_of` 归属应用标识。
    pub fn normalized_on_behalf_of(&self) -> Option<&str> {
        self.on_behalf_of
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// 声明式显式对端委托授权规则。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshDelegationGrant {
    /// 已验签的直接调用方 Mesh `peer_slug`。
    pub grantee_peer: String,
    /// 允许代理的资产主 `owner_app`（具体 slug 或 [`WILDCARD_OWNER_APP`]）。
    pub owner_app: String,
    /// 资源类型标识。
    pub resource_type: String,
    /// 最小权限动作集。
    pub actions: Vec<String>,
}

impl MeshDelegationGrant {
    /// 判断当前规则是否放行 `verified_peer` 代表 `target_owner` 执行 `resource_type:action`。
    /// [`WILDCARD_OWNER_APP`]（`"*"`）仅在 `is_known_owner(target_owner)` 为真时匹配，不隐式放行保留公共归属。
    pub fn allows<F>(
        &self,
        verified_peer: &str,
        target_owner: &str,
        resource_type: &str,
        action: &str,
        is_known_owner: F,
    ) -> bool
    where
        F: Fn(&str) -> bool,
    {
        let verified_peer = verified_peer.trim();
        let target_owner = target_owner.trim();
        let resource_type = resource_type.trim();
        let action = action.trim();
        if verified_peer.is_empty()
            || target_owner.is_empty()
            || resource_type.is_empty()
            || action.is_empty()
        {
            return false;
        }
        let owner_matches = if self.owner_app == WILDCARD_OWNER_APP {
            is_known_owner(target_owner)
        } else {
            self.owner_app == target_owner
        };
        self.grantee_peer == verified_peer
            && owner_matches
            && self.resource_type == resource_type
            && self.actions.iter().any(|allowed| allowed == action)
    }
}

/// 经被调服务验签与委托授权规则校验后生效的调用作用域。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshScope {
    /// 传输层已验签的直接调用方 Mesh `peer_slug`。
    pub verified_peer: String,
    /// 生效的最终资产归属应用 `owner_app`。
    pub owner_app: String,
    /// 是否处于跨服务委托态（`verified_peer != owner_app`）。
    pub delegated: bool,
    /// 可选操作人 ID（审计留痕）。
    pub actor_id: Option<i64>,
}

/// [`MeshScope`] 解析或资源归属校验失败错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeshScopeError {
    EmptyVerifiedPeer,
    UnknownOwnerApp(String),
    DelegationNotGranted {
        verified_peer: String,
        owner_app: String,
        resource_type: String,
        action: String,
    },
    OwnerMismatch {
        expected_owner: String,
        resource_owner: String,
    },
}

impl fmt::Display for MeshScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyVerifiedPeer => f.write_str("verified mesh peer_slug must not be empty"),
            Self::UnknownOwnerApp(owner) => write!(f, "unknown target owner_app: {owner}"),
            Self::DelegationNotGranted {
                verified_peer,
                owner_app,
                resource_type,
                action,
            } => write!(
                f,
                "mesh peer `{verified_peer}` is not granted to act on behalf of `{owner_app}` for `{resource_type}:{action}`"
            ),
            Self::OwnerMismatch {
                expected_owner,
                resource_owner,
            } => write!(
                f,
                "resource owner mismatch: expected `{expected_owner}`, got `{resource_owner}`"
            ),
        }
    }
}

impl std::error::Error for MeshScopeError {}

impl From<MeshScopeError> for AppErr {
    fn from(error: MeshScopeError) -> Self {
        let code = match &error {
            MeshScopeError::EmptyVerifiedPeer => "mesh_scope_empty_peer",
            MeshScopeError::UnknownOwnerApp(_) => "mesh_scope_unknown_owner",
            MeshScopeError::DelegationNotGranted { .. } => "mesh_delegation_denied",
            MeshScopeError::OwnerMismatch { .. } => "mesh_owner_mismatch",
        };
        AppErr::new(StatusCode::FORBIDDEN, error.to_string()).with_code(code)
    }
}

impl MeshScope {
    /// 构造直调作用域（`owner_app == verified_peer`）。
    pub fn direct(
        verified_peer: impl Into<String>,
        actor_id: Option<i64>,
    ) -> Result<Self, MeshScopeError> {
        let verified_peer = verified_peer.into().trim().to_owned();
        if verified_peer.is_empty() {
            return Err(MeshScopeError::EmptyVerifiedPeer);
        }
        Ok(Self {
            owner_app: verified_peer.clone(),
            verified_peer,
            delegated: false,
            actor_id,
        })
    }

    /// 结合已验签 `verified_peer`、可选 [`MeshDelegation`] 与授权规则解析生效的 [`MeshScope`]。
    /// `shared_owner` 为可选保留公共归属（如 `"platform"`），允许显式委托但不被 `*` 隐式匹配。
    pub fn resolve<F>(
        verified_peer: &str,
        delegation: Option<&MeshDelegation>,
        grants: &[MeshDelegationGrant],
        resource_type: &str,
        action: &str,
        is_known_owner: F,
        shared_owner: Option<&str>,
    ) -> Result<Self, MeshScopeError>
    where
        F: Fn(&str) -> bool,
    {
        let verified_peer = verified_peer.trim();
        if verified_peer.is_empty() {
            return Err(MeshScopeError::EmptyVerifiedPeer);
        }
        let actor_id = delegation.and_then(|d| d.actor_id);
        let Some(target_owner) = delegation.and_then(MeshDelegation::normalized_on_behalf_of)
        else {
            return Ok(Self {
                verified_peer: verified_peer.to_owned(),
                owner_app: verified_peer.to_owned(),
                delegated: false,
                actor_id,
            });
        };

        if target_owner == verified_peer {
            return Ok(Self {
                verified_peer: verified_peer.to_owned(),
                owner_app: verified_peer.to_owned(),
                delegated: false,
                actor_id,
            });
        }

        let is_shared = shared_owner.is_some_and(|shared| shared == target_owner);
        if !is_known_owner(target_owner) && !is_shared {
            return Err(MeshScopeError::UnknownOwnerApp(target_owner.to_owned()));
        }

        if !grants.iter().any(|rule| {
            rule.allows(
                verified_peer,
                target_owner,
                resource_type,
                action,
                &is_known_owner,
            )
        }) {
            return Err(MeshScopeError::DelegationNotGranted {
                verified_peer: verified_peer.to_owned(),
                owner_app: target_owner.to_owned(),
                resource_type: resource_type.to_owned(),
                action: action.to_owned(),
            });
        }

        Ok(Self {
            verified_peer: verified_peer.to_owned(),
            owner_app: target_owner.to_owned(),
            delegated: true,
            actor_id,
        })
    }

    /// 校验目标资源的 `owner_app` 是否属于当前作用域；
    /// 当 `allow_shared_owner` 为 `Some(shared)` 时，空归属或等于 `shared` 的公共资源放行，否则 Fail-Closed 拒绝。
    pub fn ensure_owns(
        &self,
        resource_owner: Option<&str>,
        allow_shared_owner: Option<&str>,
    ) -> Result<(), MeshScopeError> {
        let normalized = resource_owner.map(str::trim).filter(|s| !s.is_empty());
        match (normalized, allow_shared_owner) {
            (None, Some(_)) => Ok(()),
            (Some(owner), Some(shared)) if owner == shared => Ok(()),
            (Some(owner), _) if owner == self.owner_app => Ok(()),
            (other, _) => Err(MeshScopeError::OwnerMismatch {
                expected_owner: self.owner_app.clone(),
                resource_owner: other.unwrap_or("<none>").to_owned(),
            }),
        }
    }

    /// 判断当前作用域是否可读取指定归属的资源。
    pub fn can_read(&self, resource_owner: Option<&str>, allow_shared_owner: Option<&str>) -> bool {
        self.ensure_owns(resource_owner, allow_shared_owner).is_ok()
    }
}
