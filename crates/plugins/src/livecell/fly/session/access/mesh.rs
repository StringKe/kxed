use super::{FLY_APP_ACCESS_ACTION, FLY_PANEL_ACCESS_ACTION};
use crate::livecell::fly::FlyAccounts;
use kxed_core::auth::{AuthContext, AuthzRequest, EntityUid, PrincipalUid};
use kxed_livecell::fly::AppLink;
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};
use std::collections::BTreeMap;

impl FlyAccounts {
    pub(super) async fn allows_mesh_iam_spoke(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> Result<bool, String> {
        let Ok(installed) = self.installed() else {
            return Ok(false);
        };
        let Some(authorizer) = installed.authorizer.as_ref() else {
            return Ok(false);
        };
        let Some(principal) = resolve_viewer_principal(viewer, &installed) else {
            return Ok(false);
        };
        let Ok(resource) = EntityUid::new("Resource", format!("{panel}:{path}")) else {
            return Ok(false);
        };
        let auth_ctx = resolve_viewer_auth_context(viewer);
        let request = AuthzRequest::new(principal, FLY_PANEL_ACCESS_ACTION)
            .with_resource(resource, BTreeMap::new())
            .with_context(auth_ctx);
        match authorizer.inspect(&request).await {
            Ok(decision) => Ok(decision.enforce_fail_closed().is_allowed()),
            Err(error) => {
                tracing::debug!(
                    target: "kxed::livecell",
                    panel,
                    path,
                    %error,
                    "Fly spoke Cedar authorization failed; denying access (fail-closed)"
                );
                Ok(false)
            }
        }
    }

    pub(super) async fn mesh_accessible_apps(&self, viewer: &Viewer) -> Vec<AppLink> {
        let registered = self.registered_apps();
        if registered.is_empty() {
            return Vec::new();
        }
        let Ok(installed) = self.installed() else {
            return Vec::new();
        };
        let Some(authorizer) = installed.authorizer.as_ref() else {
            return Vec::new();
        };
        if !matches!(self.session_matches(viewer).await, Ok(true)) {
            return Vec::new();
        }
        let Some(principal) = resolve_viewer_principal(viewer, &installed) else {
            return Vec::new();
        };
        let auth_ctx = resolve_viewer_auth_context(viewer);
        let current_slug = installed.app_slug.as_deref();
        let candidates: Vec<_> = registered
            .into_iter()
            .filter_map(|app| {
                let expanded_url = expand_admin_url(app.url(), viewer)?;
                if !kxed_livecell::url::is_safe_href(&expanded_url) {
                    return None;
                }
                let slug = app.slug_text().unwrap_or(app.name()).to_owned();
                let resource = EntityUid::new("Resource", format!("app:{slug}")).ok()?;
                let request = AuthzRequest::new(principal.clone(), FLY_APP_ACCESS_ACTION)
                    .with_resource(resource, BTreeMap::new())
                    .with_context(auth_ctx.clone());
                Some((app, expanded_url, slug, request))
            })
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        let checks = candidates.iter().map(|(_, _, slug, request)| async {
            let permitted = match authorizer.inspect(request).await {
                Ok(decision) => decision.enforce_fail_closed().is_allowed(),
                Err(error) => {
                    tracing::debug!(
                        target: "kxed::livecell",
                        app = slug.as_str(),
                        %error,
                        "Fly app visibility Cedar authorization failed; hiding app (fail-closed)"
                    );
                    false
                }
            };
            Ok::<bool, std::convert::Infallible>(permitted)
        });
        let Ok(decisions) = kxed_livecell::fly::authorize_bounded(checks).await;
        candidates
            .into_iter()
            .zip(decisions)
            .filter_map(|((app, expanded_url, slug, _), permitted)| {
                if !permitted {
                    return None;
                }
                let mut link = AppLink::new(app.name(), expanded_url).order(app.sort_order());
                if let Some(app_slug) = app.slug_text() {
                    link = link.slug(app_slug);
                }
                if let Some(desc) = app.description_text() {
                    link = link.description(desc);
                }
                if let Some(icon) = app.icon_html() {
                    link = link.icon(icon.clone());
                }
                if let Some(cat) = app.category_text() {
                    link = link.category(cat);
                }
                if let Some(parent) = app.parent_text() {
                    link = link.parent(parent);
                }
                if app.is_active() || current_slug == Some(slug.as_str()) {
                    link = link.active();
                }
                Some(link)
            })
            .collect()
    }
}

fn resolve_viewer_principal(
    viewer: &Viewer,
    installed: &super::super::Installed,
) -> Option<PrincipalUid> {
    let default_guard = installed.auth.guard().as_str();
    let guard = viewer.guard().unwrap_or(default_guard);
    let cached_type = installed
        .stateless_sso
        .as_ref()
        .and_then(|rt| rt.cached_claims(viewer.subject()?, viewer.tenant()))
        .and_then(|claims| claims.principal_type);
    let configured_type = installed
        .principal_type
        .as_deref()
        .or(cached_type.as_deref());
    if let Some(principal) = viewer.principal() {
        if principal.entity_type.as_ref() == guard {
            if let Some(entity_type) = configured_type {
                return PrincipalUid::new(entity_type, principal.id.as_ref()).ok();
            }
        }
        return Some(principal.clone());
    }
    let subject = viewer.subject()?;
    let entity_type = configured_type.unwrap_or(guard);
    PrincipalUid::new(entity_type, subject).ok()
}

fn resolve_viewer_auth_context(viewer: &Viewer) -> AuthContext {
    let mut ctx = viewer.auth_context().clone();
    if ctx.tenant.is_none() {
        if let Some(tenant) = viewer.tenant() {
            ctx = ctx.with_tenant(tenant);
        }
    }
    ctx
}

pub(in crate::livecell::fly) fn expand_admin_url(raw: &str, viewer: &Viewer) -> Option<String> {
    let needs_host = raw.contains("{host}");
    let needs_scheme = raw.starts_with("{scheme}://");
    if !needs_host && !needs_scheme {
        return Some(raw.to_owned());
    }
    let mut expanded = if let Some(rest) = raw.strip_prefix("{scheme}://") {
        let scheme = viewer.request_scheme().unwrap_or("http");
        format!("{scheme}://{rest}")
    } else {
        raw.to_owned()
    };
    if needs_host {
        let host = viewer.request_host()?;
        let formatted = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        expanded = expanded.replacen("{host}", &formatted, 1);
    }
    (!expanded.contains('{') && !expanded.contains('}')).then_some(expanded)
}

pub(super) fn spoke_fallback_profile(viewer: &Viewer) -> ViewerProfile {
    let menu_tenants = viewer
        .tenant()
        .map(|id| vec![ViewerTenant::new(id, id).with_current(true)])
        .unwrap_or_default();
    ViewerProfile {
        display_name: viewer.subject().map(str::to_owned),
        avatar_url: None,
        roles: Vec::new(),
        menu_tenants,
    }
}
