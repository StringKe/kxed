use crate::mesh::client::MeshClient;
use crate::mesh::error::MeshError;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::types::{IamInvalidation, WILDCARD_APP_SLUG};
use crate::mesh::iam::TOPIC_INVALIDATE;
use std::collections::BTreeSet;

/// 角色变更时逐用户精准广播的上限；受影响用户超过该阈值时退化为全量缓存失效以防广播风暴。
const ROLE_BROADCAST_INDIVIDUAL_THRESHOLD: usize = 64;

impl MeshIamHub {
    pub(super) async fn maybe_broadcast_user_tenant(
        &self,
        mesh: Option<&MeshClient>,
        user_id: &str,
        tenant_id: &str,
        reason: &str,
    ) {
        if let Some(mesh) = mesh {
            self.broadcast_user_tenant_invalidation(mesh, user_id, tenant_id, reason)
                .await;
        }
    }

    pub(super) async fn invalidate_assignees(
        &self,
        mesh: &MeshClient,
        assignees: &[(String, String)],
        reason: &str,
    ) {
        if assignees.is_empty() {
            return;
        }
        if assignees.len() > ROLE_BROADCAST_INDIVIDUAL_THRESHOLD {
            self.broadcast_all_invalidation(mesh, reason).await;
            return;
        }
        let futures = assignees.iter().map(|(uid, tid)| {
            let invalidation = IamInvalidation::for_user_tenant(uid, tid, None, reason);
            async move {
                self.broadcast_invalidation(mesh, None, &invalidation).await;
            }
        });
        futures_util::future::join_all(futures).await;
    }

    pub(super) async fn broadcast_invalidation(
        &self,
        mesh: &MeshClient,
        extra_target_app: Option<&str>,
        invalidation: &IamInvalidation,
    ) {
        let mut target_set = match self.store().list_apps().await {
            Ok(apps) => apps
                .into_iter()
                .map(|app| app.app_slug)
                .collect::<BTreeSet<_>>(),
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    reason = %invalidation.reason,
                    "failed to list apps for mesh iam invalidation fanout"
                );
                BTreeSet::new()
            }
        };
        if let Some(slug) = extra_target_app.filter(|slug| *slug != WILDCARD_APP_SLUG) {
            target_set.insert(slug.to_owned());
        }
        if target_set.is_empty() {
            return;
        }
        let targets: Vec<String> = target_set.into_iter().collect();

        let futures = targets.into_iter().map(|target| {
            let mesh = mesh.clone();
            let invalidation = invalidation.clone();
            async move {
                match mesh
                    .peer(&target)
                    .broadcast_all(TOPIC_INVALIDATE, &invalidation)
                    .await
                {
                    Ok(report) if !report.is_all_delivered() => {
                        tracing::warn!(
                            target = %target,
                            delivered = report.delivered,
                            total = report.total,
                            reason = %invalidation.reason,
                            "mesh iam invalidation partially failed"
                        );
                    }
                    Ok(_) => {}
                    Err(MeshError::PeerOffline { .. } | MeshError::NotRegistered) => {
                        tracing::debug!(
                            target = %target,
                            reason = %invalidation.reason,
                            "skip mesh iam invalidation for offline peer"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            target = %target,
                            error = %err,
                            reason = %invalidation.reason,
                            "mesh iam invalidation broadcast failed"
                        );
                    }
                }
            }
        });
        futures_util::future::join_all(futures).await;
    }
}
