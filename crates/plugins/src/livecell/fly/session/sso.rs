use super::FlyAccounts;
use crate::auth::{
    AuthBackendKind, AuthConfig, AuthSessions, CedarAuthorizer, StatelessCookieFallback,
};
use crate::livecell::fly::sso::{self, FlySsoConfig};
use crate::livecell::fly::sso_revocation::SsoRevocationMode;
use crate::livecell::fly::sso_stateless::mesh_revocation::SsoRevokedEvent;
use crate::livecell::fly::sso_stateless::verify::TicketCheck;
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::session::{Session, SessionConfig};
use axum::http::{HeaderMap, HeaderValue};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::Viewer;
use std::sync::Arc;

pub(in crate::livecell::fly) fn publish_sso_surface(
    accounts: &FlyAccounts,
    sso: Option<&FlySsoConfig>,
    declaration: &mut kxed_core::plugin::PluginDeclaration,
) {
    let excluded: Vec<String> = accounts
        .account_routes()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let login_path = accounts.login_path();
    declaration.publish(crate::session::overrides::PublishedFlyLoginSurface {
        local_login_path: login_path.clone(),
        excluded_routes: excluded.clone(),
    });
    if let Some(sso) = sso {
        declaration.publish(crate::session::overrides::PublishedSessionOverrides(
            sso.to_session_overrides(&login_path, &excluded),
        ));
    }
}

pub(in crate::livecell::fly) struct InstalledSso {
    pub(in crate::livecell::fly) stateless_sso: Option<Arc<StatelessSsoRuntime>>,
    pub(in crate::livecell::fly) principal_type: Option<String>,
    pub(in crate::livecell::fly) spoke_shared_store: bool,
    pub(in crate::livecell::fly) cookie_session_backend: bool,
}

pub(in crate::livecell::fly) fn install_sso(
    context: &PluginRun,
    accounts: &FlyAccounts,
    sso: &FlySsoConfig,
    sessions: Arc<AuthSessions>,
    explicit_shared_store: bool,
    fallback_slot: &mut Option<Arc<StatelessCookieFallback>>,
) -> PluginResult<InstalledSso> {
    let guard = sessions.guard();
    let explicit_principal_type = accounts.configured_principal_type();
    let is_stateless_spoke = accounts.is_stateless_spoke();
    let auth_cfg = context.config::<AuthConfig>()?;
    let session_cfg = context.config::<SessionConfig>()?;
    let cedar = context.app_state().get::<Arc<CedarAuthorizer>>();
    let resolved_principal_type = explicit_principal_type
        .map(str::to_owned)
        .or_else(|| sso.principal_type.clone())
        .or_else(|| auth_cfg.principal_type.clone())
        .or_else(|| {
            cedar
                .as_deref()
                .and_then(|c| c.inferred_principal_type(guard.as_str()))
                .map(str::to_owned)
        });
    if let Some(pt) = resolved_principal_type.as_deref() {
        if kxed_core::auth::PrincipalUid::new(pt, "probe").is_err() {
            return Err(PluginError::config(
                "Fly SSO principal_type must be a valid Cedar entity type",
            ));
        }
    }
    let uses_shared_redis = explicit_shared_store || auth_cfg.backend == AuthBackendKind::Redis;
    if let Some(warning) = sso::diagnose_topology(sso, uses_shared_redis, session_cfg.backend) {
        tracing::warn!(target: "kxed::livecell", "{warning}");
    }
    let cookie_session_backend = session_cfg.backend == crate::session::SessionBackendKind::Cookie;
    let stateless_sso = if sso.enabled && sso.stateless {
        let default_ttl = auth_cfg.stateful_of(guard.as_str()).session_lifetime;
        let app_cfg = context.config::<kxed_core::crypto::AppConfig>()?;
        let probe = context.process_local_probe()?;
        let explicit_secure = probe.configured("session.cookie.secure")?;
        let cookie_secure = session_cfg
            .cookie
            .effective_secure(explicit_secure, &app_cfg);
        let mut runtime =
            StatelessSsoRuntime::from_config(sso, guard.clone(), cookie_secure, default_ttl)
                .map_err(PluginError::config)?
                .with_principal_type(resolved_principal_type.clone());
        if sso.login_url.is_none() && !is_stateless_spoke {
            runtime = runtime.with_local_sessions(sessions);
        }
        if let Some(cedar) = cedar {
            runtime = runtime.with_entity_store(cedar.store().clone());
        }
        let runtime = Arc::new(runtime);
        wire_mesh_sso_revocation(context, &auth_cfg, sso, is_stateless_spoke, &runtime)?;
        if let Some(fallback) = context.app_state().get::<StatelessCookieFallback>() {
            fallback.install(runtime.clone());
            *fallback_slot = Some(fallback);
        }
        Some(runtime)
    } else {
        None
    };
    let spoke_shared_store =
        sso.enabled && !sso.stateless && sso.login_url.is_some() && uses_shared_redis;
    Ok(InstalledSso {
        stateless_sso,
        principal_type: resolved_principal_type,
        spoke_shared_store,
        cookie_session_backend,
    })
}

impl FlyAccounts {
    /// 验签单个无状态 SSO Cookie 值（校验 AEAD 签名、Cookie 名称域绑定、版本号、过期时间与 `revocation_check` 撤销钩子）。
    /// 未启用无状态 SSO、Cookie 为空/篡改/过期/已撤销时均返回 `None`。
    pub async fn verify_sso_cookie(&self, cookie_value: &str) -> Option<StatelessSsoClaims> {
        let token = cookie_value.trim();
        if token.is_empty() {
            return None;
        }
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        rt.verify_token(token).await
    }

    /// 从 HTTP 请求头中按当前配置的 SSO Cookie 名提取并验签无状态 SSO 票据（同步执行过期与 `revocation_check` 撤销校验）。
    pub async fn verify_sso_headers(&self, headers: &HeaderMap) -> Option<StatelessSsoClaims> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        rt.verify_headers(headers).await
    }

    pub(in crate::livecell::fly) async fn current_with_headers(
        &self,
        session: &Session,
        headers: &HeaderMap,
    ) -> Result<Option<Viewer>, AccountError> {
        if let Some(viewer) = self.current(session).await? {
            return Ok(Some(viewer));
        }
        let installed = self.installed()?;
        let Some(rt) = installed.stateless_sso.as_ref() else {
            return Ok(None);
        };
        let Some(token) = rt.ticket(headers) else {
            return Ok(None);
        };
        // Hub 失联不能当成未登录：账户页会跳回 Hub 登录，Hub 认得会话又签回来，形成循环。
        let claims = match rt.check_ticket(&token).await {
            TicketCheck::Valid(claims) => *claims,
            TicketCheck::Rejected => return Ok(None),
            TicketCheck::Unavailable => return Err(AccountError::Unavailable),
        };
        let viewer = claims.to_viewer_with_principal_type(
            rt.guard().as_str(),
            installed.principal_type.as_deref(),
        );
        Ok(Some(self.enrich_viewer(viewer, None)))
    }

    /// Hub 侧在业务推进用户吊销水位（如 `sso_revoked_before`、离职、强制下线）后主动向已连接 Spoke 推送失效通知；
    /// 即使漏推或丢包，Spoke 也会在 `cache_ttl_secs`（默认 15s）内经 Mesh RPC 自动拉取权威结论。
    pub fn notify_sso_user_revoked(&self, user_id: &str, revoked_before: i64) {
        if let Ok(installed) = self.installed() {
            if let Some(rt) = &installed.stateless_sso {
                rt.evict_user(user_id);
                rt.broadcast_revoked(SsoRevokedEvent::UserRevokedBefore {
                    user_id: user_id.to_owned(),
                    revoked_before,
                });
            }
        }
    }

    /// 通知同父域 Spoke 与外部注册钩子（如 OIDC Provider）某用户的单个浏览器会话已结束。
    pub fn notify_sso_session_revoked(&self, user_id: &str, session_id: &str) {
        if let Ok(installed) = self.installed() {
            installed.sso.trigger_session_revoked(user_id, session_id);
            if let Some(rt) = &installed.stateless_sso {
                rt.evict_session(user_id, session_id);
                let now = now_unix().unwrap_or(0);
                let exp = now.saturating_add(i64::try_from(rt.ttl().as_secs()).unwrap_or(86_400));
                rt.broadcast_revoked(SsoRevokedEvent::SessionRevoked {
                    user_id: user_id.to_owned(),
                    session_id: session_id.to_owned(),
                    exp,
                });
            }
        }
    }

    pub(in crate::livecell) fn stateless_claims(
        &self,
        viewer: &Viewer,
    ) -> Option<StatelessSsoClaims> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        let subject = viewer.subject()?;
        rt.cached_claims(subject, viewer.tenant())
    }

    pub(in crate::livecell::fly) async fn issue_stateless_cookie(&self, session: &Session) -> Option<HeaderValue> {
        self.issue_stateless_cookie_after(session, None).await
    }

    /// 签发无状态 SSO Cookie；原地轮换安全戳时传 `min_issued_at` 避免同秒被 `revoked_before` 误杀。
    pub(in crate::livecell::fly) async fn issue_stateless_cookie_after(&self, session: &Session, min_issued_at: Option<i64>) -> Option<HeaderValue> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        let viewer = self.current(session).await.ok().flatten()?;
        let now = now_unix()?;
        let issued_at = min_issued_at.map_or(now, |floor| now.max(floor));
        let exp = issued_at.saturating_add(rt.ttl().as_secs() as i64);
        let mut claims = StatelessSsoClaims::new(viewer.subject()?.to_owned(), issued_at, exp);
        if let Some(sid) = viewer.auth_session() {
            claims = claims.with_session_id(sid);
        }
        if let Some(pt) = installed.principal_type.clone().or_else(|| {
            viewer
                .principal()
                .filter(|p| p.entity_type.as_ref() != rt.guard().as_str())
                .map(|p| p.entity_type.to_string())
        }) {
            claims = claims.with_principal_type(pt);
        }
        if let Some(tenant) = viewer.tenant() {
            claims = claims.with_tenant(tenant);
        }
        if let Ok(service) = self.service() {
            if let Ok(profile) = service.profile(&viewer).await {
                if !profile.display_name.trim().is_empty() {
                    claims = claims.with_name(profile.display_name.clone());
                }
                if !profile.identifier().is_empty() {
                    claims = claims.with_email(profile.identifier());
                }
            }
        }
        if let Ok(Some(role)) = self
            .role_of_subject(viewer.subject(), viewer.tenant())
            .await
        {
            claims = claims.with_roles([role]);
        }
        rt.set_cookie_header(&claims)
    }

    /// 生成清除同父域无状态 SSO Cookie 的 `Set-Cookie` 响应头并驱逐缓存。
    pub fn clear_stateless_cookie(&self, viewer: Option<&Viewer>) -> Option<HeaderValue> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        if let Some(subject) = viewer.and_then(Viewer::subject) {
            rt.evict_user(subject);
        }
        rt.clear_cookie_header()
    }
}

fn wire_mesh_sso_revocation(
    context: &PluginRun,
    auth_cfg: &AuthConfig,
    sso: &FlySsoConfig,
    is_stateless_spoke: bool,
    runtime: &Arc<StatelessSsoRuntime>,
) -> PluginResult {
    if sso.revocation.mode == SsoRevocationMode::Off {
        return Ok(());
    }
    #[cfg(feature = "mesh")]
    {
        use crate::livecell::fly::sso_stateless::mesh_revocation::wire::{
            build_spoke_hook, build_spoke_session_ender, register_hub_rpc, HubRevocationBroadcaster,
        };
        use crate::mesh::client::MeshRuntime;
        use crate::mesh::plugin::MeshHandlerRegistrar;

        let state = context.app_state();
        let mesh_rt = state.get::<MeshRuntime>();
        let registrar = state.get::<MeshHandlerRegistrar>();
        let is_hub = sso.login_url.is_none() && !is_stateless_spoke;

        if is_hub {
            if let (Some(mesh_rt), Some(registrar)) = (mesh_rt, registrar) {
                register_hub_rpc(&registrar, Arc::downgrade(runtime));
                runtime.install_hub_broadcaster(HubRevocationBroadcaster::new(
                    mesh_rt,
                    kxed_core::AppCtx::new(state),
                ));
            } else if sso.revocation.mode == SsoRevocationMode::Mesh {
                return Err(PluginError::config(
                    "fly.accounts.sso.revocation.mode = 'mesh' requires MeshPlugin on Hub",
                ));
            }
            return Ok(());
        }

        if let Some(mesh_rt) = mesh_rt {
            let hub_peer = sso
                .revocation
                .hub_peer
                .clone()
                .or_else(|| auth_cfg.sync.hub_peer.clone())
                .unwrap_or_else(|| "hub".to_owned());
            runtime.install_hub_session_ender(build_spoke_session_ender(
                Arc::clone(&mesh_rt),
                kxed_core::AppCtx::new(state.clone()),
                hub_peer.clone(),
                &sso.revocation,
            ));
            let hook = build_spoke_hook(
                mesh_rt,
                kxed_core::AppCtx::new(state),
                hub_peer,
                &sso.revocation,
                registrar.as_deref(),
                Arc::downgrade(runtime),
            );
            runtime.install_mesh_revocation_check(hook);
        } else if sso.revocation.mode == SsoRevocationMode::Mesh {
            return Err(PluginError::config(
                "fly.accounts.sso.revocation.mode = 'mesh' requires MeshPlugin on Spoke",
            ));
        } else {
            tracing::warn!(
                target: "kxed::livecell::sso",
                "stateless SSO spoke started without MeshPlugin; remote revocation checks are inactive"
            );
        }
        Ok(())
    }
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (context, auth_cfg, is_stateless_spoke, runtime);
        if sso.revocation.mode == SsoRevocationMode::Mesh {
            return Err(PluginError::config(
                "fly.accounts.sso.revocation.mode = 'mesh' requires the `mesh` feature",
            ));
        }
        Ok(())
    }
}
