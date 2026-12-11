use super::{now_unix, StatelessSsoClaims, StatelessSsoRuntime, MAX_CACHED_CLAIMS};
use crate::auth::StoredEdge;
use futures_util::future::join_all;
use kxed_core::audit::Actor;
use kxed_core::auth::EntityUid;
use std::collections::BTreeSet;

impl StatelessSsoRuntime {
    /// 将验签通过的 `claims.roles` 同步写入共享 `EntityStore`（含与 Cookie 匹配的到期时间），
    /// 并撤销该用户上次由无状态 SSO 同步但本次已移除的角色边，防止权限残留。
    pub(super) async fn sync_roles_to_entity_store(&self, claims: &StatelessSsoClaims) {
        let Some(store) = self.entity_store.as_ref() else {
            return;
        };
        let entity_type = self.effective_principal_type(claims);
        let Ok(child) = EntityUid::new(entity_type, claims.user_id.as_str()) else {
            return;
        };
        let next_roles: BTreeSet<EntityUid> = claims
            .roles
            .iter()
            .filter_map(|role| parse_role_entity_uid(role))
            .collect();
        let prev = self
            .synced_roles
            .read()
            .ok()
            .and_then(|guard| guard.get(&claims.user_id).cloned());
        if let Some((prev_child, prev_exp, prev_roles)) = &prev {
            if *prev_child == child && *prev_exp == claims.exp && *prev_roles == next_roles {
                return;
            }
        }
        let actor = Actor::system();
        let reason = "fly.sso.stateless.sync";
        if let Some((prev_child, _, prev_roles)) = &prev {
            let stale: Vec<&EntityUid> = if *prev_child == child {
                prev_roles.difference(&next_roles).collect()
            } else {
                prev_roles.iter().collect()
            };
            join_all(stale.into_iter().map(|removed| {
                let actor = &actor;
                async move {
                    if let Err(error) = store.revoke_edge(prev_child, removed, actor, reason).await
                    {
                        tracing::warn!(
                            target: "kxed::livecell",
                            user_id = %claims.user_id,
                            role = %removed,
                            %error,
                            "failed to revoke stale stateless SSO role from Cedar EntityStore"
                        );
                    }
                }
            }))
            .await;
        }
        let exp_us = claims.exp.saturating_mul(1_000_000);
        join_all(next_roles.iter().map(|parent| {
            let edge = StoredEdge::new(child.clone(), parent.clone(), &actor, reason)
                .with_expires_at_us(exp_us);
            let actor = &actor;
            async move {
                if let Err(error) = store.grant_edge(edge, actor, reason).await {
                    tracing::warn!(
                        target: "kxed::livecell",
                        user_id = %claims.user_id,
                        role = %parent,
                        %error,
                        "failed to sync stateless SSO role into Cedar EntityStore"
                    );
                }
            }
        }))
        .await;
        if let Ok(mut guard) = self.synced_roles.write() {
            if guard.len() >= MAX_CACHED_CLAIMS {
                let now = now_unix().unwrap_or(claims.issued_at);
                guard.retain(|_, (_, exp, _)| *exp > now);
                if guard.len() >= MAX_CACHED_CLAIMS {
                    guard.clear();
                }
            }
            if next_roles.is_empty() {
                guard.remove(&claims.user_id);
            } else {
                guard.insert(claims.user_id.clone(), (child, claims.exp, next_roles));
            }
        }
    }

    pub(crate) async fn revoke_synced_roles(&self, user_id: &str) {
        let Some(store) = self.entity_store.as_ref() else {
            return;
        };
        let removed = self
            .synced_roles
            .write()
            .ok()
            .and_then(|mut guard| guard.remove(user_id));
        let Some((child, _, roles)) = removed else {
            return;
        };
        let actor = Actor::system();
        let reason = "fly.sso.stateless.revoke";
        join_all(roles.into_iter().map(|parent| {
            let child = &child;
            let actor = &actor;
            async move {
                if let Err(error) = store.revoke_edge(child, &parent, actor, reason).await {
                    tracing::warn!(
                        target: "kxed::livecell",
                        user_id,
                        role = %parent,
                        %error,
                        "failed to revoke stateless SSO role on eviction"
                    );
                }
            }
        }))
        .await;
    }
}

fn parse_role_entity_uid(raw: &str) -> Option<EntityUid> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((entity_type, raw_id)) = trimmed.rsplit_once("::") {
        let id = raw_id
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw_id);
        return EntityUid::new(entity_type, id).ok();
    }
    EntityUid::new("Role", trimmed).ok()
}
