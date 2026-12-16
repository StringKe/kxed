use kxed_core::auth::AuthContext;
use std::collections::{BTreeMap, BTreeSet};

/// 受限令牌（PAT）产品级粗粒度 ability 到 Cedar 动作 ID 的策略映射表（默认 fail-closed）。
/// 映射展开仅作用于 `builtin-forbid-restricted-token-out-of-scope` 护栏，绝不绕过主体自身 Cedar 策略或停用护栏。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenAbilityMap {
    ability_to_actions: BTreeMap<String, BTreeSet<String>>,
    allow_wildcard: bool,
}

impl TokenAbilityMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// 显式开启或关闭通配 ability `"*"` 放行受限令牌范围护栏（默认 `false`，严格 fail-closed）。
    #[must_use]
    pub fn with_wildcard(mut self, allow: bool) -> Self {
        self.allow_wildcard = allow;
        self
    }

    /// 登记一条粗粒度 ability 到单个 Cedar 动作 ID 的映射（忽略空或全空白键/值）。
    #[must_use]
    pub fn grant_one(
        mut self,
        ability: impl Into<String>,
        action_id: impl Into<String>,
    ) -> Self {
        let ability = ability.into();
        let action_id = action_id.into();
        let ability = ability.trim();
        let action_id = action_id.trim();
        if !ability.is_empty() && !action_id.is_empty() {
            self.ability_to_actions
                .entry(ability.to_owned())
                .or_default()
                .insert(action_id.to_owned());
        }
        self
    }

    /// 登记一条粗粒度 ability 到一组 Cedar 动作 ID 的映射（支持多对多累加）。
    #[must_use]
    pub fn grant<I, S>(mut self, ability: impl Into<String>, action_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let ability = ability.into();
        let ability = ability.trim();
        if ability.is_empty() {
            return self;
        }
        let entry = self
            .ability_to_actions
            .entry(ability.to_owned())
            .or_default();
        for action_id in action_ids {
            let action_id = action_id.into();
            let action_id = action_id.trim();
            if !action_id.is_empty() {
                entry.insert(action_id.to_owned());
            }
        }
        self
    }

    /// 查询该映射表是否允许 `"*"` 通配 ability。
    pub fn allows_wildcard(&self) -> bool {
        self.allow_wildcard
    }

    /// 结合映射表展开受限令牌的 `token_abilities` 供 Cedar 引擎求值（不篡改调用方原始上下文与审计记录）。
    pub fn expand_context(&self, auth_ctx: &AuthContext, action_id: &str) -> AuthContext {
        if !auth_ctx.is_restricted_token || (self.ability_to_actions.is_empty() && !self.allow_wildcard)
        {
            return auth_ctx.clone();
        }
        let mut expanded = auth_ctx.clone();
        for ability in &auth_ctx.token_abilities {
            if self.allow_wildcard && ability == "*" {
                if !action_id.trim().is_empty() {
                    expanded.token_abilities.insert(action_id.to_owned());
                }
                continue;
            }
            if let Some(mapped) = self.ability_to_actions.get(ability) {
                for target in mapped {
                    expanded.token_abilities.insert(target.clone());
                }
            }
        }
        expanded
    }
}
