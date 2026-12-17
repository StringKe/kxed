use super::{AuthSyncSpoke, SpokeManifestStatus};
use crate::auth::engine::store::{is_authority_switched, normalize_authority_id};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ManifestRegistration {
    #[default]
    NeverRegistered,
    /// 已向该 Hub 权威实例完成注册（`authority_id` / `digest` 为 `None` 仅兼容旧回执）。
    Registered {
        authority_id: Option<String>,
        digest: Option<String>,
    },
    /// 检测到 Hub 权威实例切换后失效，需自动幂等重注册。
    Invalidated,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ManifestRegisterDiagnostics {
    pub(super) consecutive_failures: u32,
    pub(super) last_error: Option<String>,
}

impl AuthSyncSpoke {
    /// 返回本地清单的内容摘要（与 [`super::AppAuthzManifest::digest`] 一致）。
    pub fn manifest_digest(&self) -> &str {
        &self.local_digest
    }

    /// 清单是否已向当前 Hub 权威实例成功注册（权威实例切换或摘要不一致时立即返回 `false`）。
    pub fn is_manifest_registered(&self) -> bool {
        let current = self.authorizer.authority_id();
        match &*self.manifest_registration.read() {
            ManifestRegistration::Registered {
                authority_id,
                digest,
            } => {
                if is_authority_switched(authority_id.as_deref(), current.as_deref()) {
                    return false;
                }
                digest
                    .as_deref()
                    .is_none_or(|accepted| accepted == self.local_digest)
            }
            ManifestRegistration::NeverRegistered | ManifestRegistration::Invalidated => false,
        }
    }

    /// 返回当前已确认接受清单的 Hub 权威实例标识（未注册或已失效时返回 `None`）。
    pub fn registered_authority_id(&self) -> Option<String> {
        if !self.is_manifest_registered() {
            return None;
        }
        match &*self.manifest_registration.read() {
            ManifestRegistration::Registered { authority_id, .. } => authority_id.clone(),
            _ => None,
        }
    }

    /// 返回 Spoke 本地观测到的清单注册状态快照（供排障、健康探针与管理面查询）。
    pub fn manifest_status(&self) -> SpokeManifestStatus {
        let registered = self.is_manifest_registered();
        let (accepted_digest, authority_id) = match &*self.manifest_registration.read() {
            ManifestRegistration::Registered {
                authority_id,
                digest,
            } if registered => (digest.clone(), authority_id.clone()),
            _ => (None, None),
        };
        let diag = self.register_diagnostics.read();
        SpokeManifestStatus {
            app_slug: self.manifest.app_slug.clone(),
            build_version: self.manifest.build_version.clone(),
            local_digest: self.local_digest.clone(),
            registered,
            accepted_digest,
            authority_id,
            consecutive_failures: diag.consecutive_failures,
            last_error: diag.last_error.clone(),
        }
    }

    /// 曾注册过清单且当前权威实例已切换导致失效时返回 `true`，供同步路径自动触发恢复。
    #[cfg(feature = "mesh")]
    pub(super) fn should_reregister_manifest(&self) -> bool {
        let current = self.authorizer.authority_id();
        match &*self.manifest_registration.read() {
            ManifestRegistration::Invalidated => true,
            ManifestRegistration::Registered {
                authority_id,
                digest,
            } => {
                is_authority_switched(authority_id.as_deref(), current.as_deref())
                    || digest
                        .as_deref()
                        .is_some_and(|accepted| accepted != self.local_digest)
            }
            ManifestRegistration::NeverRegistered => false,
        }
    }

    /// 收到 Hub 权威实例标识时对账清单注册状态：实例切换则立即置为失效，旧回执缺标识时补齐。
    pub(super) fn reconcile_manifest_authority(&self, incoming_auth: Option<&str>) {
        let Some(incoming) = normalize_authority_id(incoming_auth) else {
            return;
        };
        let mut guard = self.manifest_registration.write();
        match &mut *guard {
            ManifestRegistration::NeverRegistered | ManifestRegistration::Invalidated => {}
            ManifestRegistration::Registered { authority_id, .. } => match authority_id {
                None => *authority_id = Some(incoming.to_owned()),
                Some(registered) if registered.as_str() != incoming => {
                    *guard = ManifestRegistration::Invalidated;
                }
                Some(_) => {}
            },
        }
    }

    /// 记录清单已由指定 Hub 权威实例接受（若与当前本地已切换的权威实例冲突则保持失效，防止迟到回执污染）。
    pub fn mark_manifest_registered(&self, ack_authority: Option<&str>) {
        self.mark_manifest_registered_with_digest(ack_authority, None);
    }

    /// 记录清单已由指定 Hub 权威实例与内容摘要接受。
    pub(super) fn mark_manifest_registered_with_digest(
        &self,
        ack_authority: Option<&str>,
        ack_digest: Option<&str>,
    ) {
        let norm_ack = normalize_authority_id(ack_authority);
        let current = self.authorizer.authority_id();
        let mut guard = self.manifest_registration.write();
        if is_authority_switched(norm_ack, current.as_deref()) {
            // 防止迟到的旧 Hub 回执覆盖刚切换到新 Hub 的失效标记。
            *guard = ManifestRegistration::Invalidated;
            return;
        }
        let recorded = norm_ack.or(current.as_deref()).map(str::to_owned);
        let norm_digest = ack_digest
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        *guard = ManifestRegistration::Registered {
            authority_id: recorded,
            digest: norm_digest,
        };
        drop(guard);
        let mut diag = self.register_diagnostics.write();
        diag.consecutive_failures = 0;
        diag.last_error = None;
    }

    #[cfg(feature = "mesh")]
    pub(super) fn record_manifest_register_failure(&self, err: &str) -> u32 {
        let mut diag = self.register_diagnostics.write();
        diag.consecutive_failures = diag.consecutive_failures.saturating_add(1);
        diag.last_error = Some(err.to_owned());
        diag.consecutive_failures
    }
}
