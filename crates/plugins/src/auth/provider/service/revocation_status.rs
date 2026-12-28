use super::{ClientCredentials, OAuthProviderService};
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError, SubjectRevocationStatus};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 单次 `/revocation-status` 批量查询允许的主体上限。
pub const MAX_REVOCATION_STATUS_SUBS: usize = 100;

/// 吊销状态查询请求体（Back-Channel 回退端点）。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RevocationStatusRequest {
    pub subs: Vec<String>,
}

/// 吊销状态查询响应体（Back-Channel 回退端点）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RevocationStatusResponse {
    pub statuses: BTreeMap<String, SubjectRevocationStatus>,
}

impl OAuthProviderService {
    /// 供已认证机密客户端批量查询主体活跃状态、撤销水位与可选客户端角色（Back-Channel 回退端点）。
    pub async fn handle_revocation_status(
        &self,
        creds: ClientCredentials,
        req: RevocationStatusRequest,
    ) -> Result<RevocationStatusResponse, OAuthProviderError> {
        let client = self.authenticate_client(creds, None, None, true).await?;
        if req.subs.len() > MAX_REVOCATION_STATUS_SUBS {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "too many subs in one batch",
            ));
        }
        let mut unique = BTreeSet::new();
        let mut normalized = Vec::with_capacity(req.subs.len());
        for raw in req.subs {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if unique.insert(trimmed.to_owned()) {
                normalized.push(trimmed.to_owned());
            }
        }
        let mut fetched = if normalized.is_empty() {
            BTreeMap::new()
        } else {
            self.subjects
                .load_revocation_statuses(&normalized, &client.client_id, &client.allowed_scopes)
                .await?
        };
        let mut statuses = BTreeMap::new();
        for sub in normalized {
            let entry = fetched.remove(&sub).unwrap_or(SubjectRevocationStatus {
                active: false,
                sso_revoked_before: None,
                app_roles: None,
                extra: BTreeMap::new(),
            });
            statuses.insert(sub, entry);
        }
        Ok(RevocationStatusResponse { statuses })
    }
}
