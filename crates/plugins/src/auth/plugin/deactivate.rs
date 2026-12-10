use super::AuthPlugin;
use crate::auth::engine::{now_utc_us, CedarAuthorizer, StoredEntity};
use crate::auth::sync::{AuthSyncHub, AuthzInvalidationEvent};
use crate::auth::{AuthGuards, RevokeScope};
use kxed_core::audit::{within_actor, Actor};
use kxed_core::auth::{AttrValue, AuthzError, EntityUid};
use std::sync::Arc;

/// 主体停用结果汇总（会话/PAT 撤销总数与可选 Mesh 失效广播事件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeactivatePrincipalReport {
    pub principal: EntityUid,
    pub revoked_sessions: u64,
    pub invalidation: Option<AuthzInvalidationEvent>,
}

impl AuthPlugin {
    /// 停用主体：串联全部守卫的会话撤销与 PAT 令牌吊销、`EntityStore` 停用标记（`active = false`），
    /// 并在启用 `auth::sync`（Hub 模式）时构造并经 Mesh 广播版本化失效通知。
    pub async fn deactivate_principal(
        state: &kxed_core::plugin::AppState,
        principal: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<DeactivatePrincipalReport, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }

        let mut revoked_sessions = 0u64;
        if let Some(guards) = state.get::<AuthGuards>() {
            revoked_sessions = within_actor(actor.clone(), async {
                let mut total = 0u64;
                for sessions in guards.iter() {
                    let count = sessions
                        .revoke(principal.id(), RevokeScope::All)
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!(
                                "failed to revoke sessions for {principal}: {err}"
                            ))
                        })?;
                    total = total.saturating_add(count);
                }
                Ok::<u64, AuthzError>(total)
            })
            .await?;
        }

        let mut invalidation = None;
        let cedar: Option<Arc<CedarAuthorizer>> = state
            .get::<Arc<CedarAuthorizer>>()
            .map(|c| Arc::clone(&*c))
            .or_else(|| state.get::<CedarAuthorizer>());
        if let Some(cedar) = cedar {
            let store = cedar.store();
            let mut entity = store
                .load_closure(std::slice::from_ref(principal), now_utc_us())
                .await?
                .into_iter()
                .find(|e| &e.uid == principal)
                .unwrap_or_else(|| StoredEntity::new(principal.clone()));
            entity
                .attrs
                .insert("active".to_owned(), AttrValue::Bool(false));
            store.upsert_entity(entity, actor, reason).await?;

            if let Some(hub) = state.get::<AuthSyncHub>() {
                let event = hub
                    .build_invalidation(vec![principal.clone()], false)
                    .await?;
                #[cfg(feature = "mesh")]
                {
                    let _ = hub.broadcast_invalidation(&event).await;
                }
                invalidation = Some(event);
            }
        }

        Ok(DeactivatePrincipalReport {
            principal: principal.clone(),
            revoked_sessions,
            invalidation,
        })
    }
}
