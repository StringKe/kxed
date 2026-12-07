use super::FlyAccounts;
use crate::auth::{AuthBackendKind, AuthConfig, StatelessCookieFallback};
use crate::livecell::fly::sso::{self, FlySsoConfig};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::session::{Session, SessionConfig};
use axum::http::{HeaderMap, HeaderValue};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::GuardName;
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

#[cfg(feature = "mesh-iam")]
pub(in crate::livecell::fly) struct MeshIamRuntime {
    pub spoke: Option<(crate::mesh::iam::MeshIamSpoke, crate::mesh::MeshClient)>,
    pub hub: Option<crate::mesh::iam::MeshIamHub>,
    pub local_slug: String,
}

#[cfg(feature = "mesh-iam")]
pub(in crate::livecell::fly) fn resolve_mesh_iam(context: &PluginRun) -> MeshIamRuntime {
    use crate::mesh::AppCtxMesh as _;
    let state = context.app_state();
    let spoke = state
        .get::<crate::mesh::iam::MeshIamSpoke>()
        .map(|s| ((*s).clone(), kxed_core::AppCtx::new(state.clone()).mesh()));
    let hub = state
        .get::<crate::mesh::iam::MeshIamHub>()
        .map(|h| (*h).clone());
    let local_slug = context
        .config::<kxed_core::crypto::AppConfig>()
        .ok()
        .and_then(|cfg| cfg.effective_slug())
        .unwrap_or_else(|| "kxed".to_owned());
    MeshIamRuntime {
        spoke,
        hub,
        local_slug,
    }
}

pub(in crate::livecell::fly) fn install_sso(
    context: &PluginRun,
    sso: &FlySsoConfig,
    guard: &GuardName,
    explicit_shared_store: bool,
    fallback_slot: &mut Option<Arc<StatelessCookieFallback>>,
) -> PluginResult<(Option<Arc<StatelessSsoRuntime>>, bool, bool)> {
    let auth_cfg = context.config::<AuthConfig>()?;
    let session_cfg = context.config::<SessionConfig>()?;
    let uses_shared_redis = explicit_shared_store || auth_cfg.backend == AuthBackendKind::Redis;
    if let Some(warning) = sso::diagnose_topology(sso, uses_shared_redis, session_cfg.backend) {
        tracing::warn!(target: "kxed::livecell", "{warning}");
    }
    let stateless_sso = if sso.enabled && sso.stateless {
        let default_ttl = auth_cfg.stateful_of(guard.as_str()).session_lifetime;
        let app_cfg = context.config::<kxed_core::crypto::AppConfig>()?;
        let probe = context.process_local_probe()?;
        let explicit_secure = probe.configured("session.cookie.secure")?;
        let cookie_secure = session_cfg
            .cookie
            .effective_secure(explicit_secure, &app_cfg);
        let runtime = Arc::new(
            StatelessSsoRuntime::from_config(sso, guard.clone(), cookie_secure, default_ttl)
                .map_err(PluginError::config)?,
        );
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
    let cookie_session_backend = session_cfg.backend == crate::session::SessionBackendKind::Cookie;
    Ok((stateless_sso, spoke_shared_store, cookie_session_backend))
}

impl FlyAccounts {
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
        Ok(rt
            .verify_headers(headers)
            .await
            .map(|claims| claims.to_viewer(rt.guard().as_str())))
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

    pub(in crate::livecell::fly) async fn issue_stateless_cookie(
        &self,
        session: &Session,
    ) -> Option<HeaderValue> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        let viewer = self.current(session).await.ok().flatten()?;
        let user_id = viewer.subject()?.to_owned();
        let now = now_unix()?;
        let exp = now.saturating_add(rt.ttl().as_secs() as i64);
        let mut claims = StatelessSsoClaims::new(user_id, now, exp);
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

    pub(in crate::livecell::fly) fn clear_stateless_cookie(
        &self,
        viewer: Option<&Viewer>,
    ) -> Option<HeaderValue> {
        let installed = self.installed().ok()?;
        let rt = installed.stateless_sso.as_ref()?;
        if let Some(subject) = viewer.and_then(Viewer::subject) {
            rt.evict_user(subject);
        }
        rt.clear_cookie_header()
    }
}
