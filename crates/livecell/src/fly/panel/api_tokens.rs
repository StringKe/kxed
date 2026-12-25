//! Panel 可选的个人 API Token（PAT）自助管理页：调用 `Panel::with_api_tokens` 才挂载 `{base}/account/tokens` 路由、侧栏导航与用户菜单入口，默认完全关闭。

use super::{Entry, Label, Panel, Visibility, routes};
use crate::fly::ResourceRoutes;
use crate::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, ApiTokensPage,
    IssueApiTokenRequest, IssuedApiToken, SharedApiTokenService, validate_ability_catalog,
    validate_issue_request,
};
use crate::sdui::{ComponentBox, MountError, RouteSkeleton, Viewer};
use std::sync::Arc;

pub(super) const API_TOKENS_SUBPATH: &str = "account/tokens";

pub(super) struct ApiTokensConfig {
    abilities: Arc<[AbilityOption]>,
    service: Option<SharedApiTokenService>,
    pattern: String,
}

impl ApiTokensConfig {
    pub(super) fn bound_url<'a>(&self, param: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
        Some(ResourceRoutes::new(&self.pattern).bind_with(param)?.index())
    }
}

/// 在服务层前置能力目录白名单校验，防止任何绕过表单的非法能力码进入底层服务。
struct CatalogCheckedService {
    inner: SharedApiTokenService,
    abilities: Arc<[AbilityOption]>,
}

impl ApiTokenService for CatalogCheckedService {
    async fn list(&self, viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        self.inner.list(viewer).await
    }

    async fn issue(
        &self,
        viewer: &Viewer,
        mut request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        if viewer.impersonator().is_some() {
            return Err(ApiTokenError::ImpersonationForbidden);
        }
        validate_issue_request(&request, &self.abilities, self.inner.max_expiry_days())?;
        if self.abilities.is_empty() && request.abilities.is_empty() {
            request.abilities.push("*".to_owned());
        }
        self.inner.issue(viewer, request).await
    }

    async fn revoke(&self, viewer: &Viewer, token_id: &str) -> Result<(), ApiTokenError> {
        self.inner.revoke(viewer, token_id).await
    }

    fn max_expiry_days(&self) -> u32 {
        self.inner.max_expiry_days()
    }

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.inner.token_issuance_paused_reason()
    }
}

impl Panel {
    /// 启用后台个人 API Token（PAT）自助管理页（`{base}/account/tokens`，若与账户中心前缀冲突则回退为 `{base}/tokens`），数据面取自 `PanelAccess::api_tokens()`；默认关闭。
    pub fn with_api_tokens(mut self, abilities: impl IntoIterator<Item = AbilityOption>) -> Self {
        let abilities: Arc<[AbilityOption]> = abilities.into_iter().collect();
        let pattern = api_tokens_pattern(&self.base, self.shared.account_links.as_ref());
        self.shared.api_tokens = Some(ApiTokensConfig {
            abilities,
            service: None,
            pattern,
        });
        self
    }

    /// 启用后台个人 API Token（PAT）自助管理页并显式指定自定义 [`ApiTokenService`] 实现。
    pub fn with_api_tokens_service(
        mut self,
        abilities: impl IntoIterator<Item = AbilityOption>,
        service: impl ApiTokenService,
    ) -> Self {
        let abilities: Arc<[AbilityOption]> = abilities.into_iter().collect();
        let pattern = api_tokens_pattern(&self.base, self.shared.account_links.as_ref());
        self.shared.api_tokens = Some(ApiTokensConfig {
            abilities,
            service: Some(SharedApiTokenService::new(service)),
            pattern,
        });
        self
    }

    pub(super) fn prepare_api_tokens(&mut self) -> Result<(), MountError> {
        let Some(config) = &self.shared.api_tokens else {
            return Ok(());
        };
        if validate_ability_catalog(&config.abilities).is_err() {
            return Err(MountError::InvalidPath);
        }
        let service = config
            .service
            .clone()
            .or_else(|| self.default_api_tokens.clone())
            .ok_or(MountError::InvalidPath)?;
        let abilities = config.abilities.clone();
        let guarded = SharedApiTokenService::new(CatalogCheckedService {
            inner: service,
            abilities: abilities.clone(),
        });
        let label = Label::new(|page| crate::fly::i18n::text(page, "fly-api-tokens-title", &[]))
            .icon(crate::fly::icons::key());
        let visible: Visibility = Arc::new(|viewer, _| {
            let signed_in = viewer.is_authenticated();
            Box::pin(async move { Ok(signed_in) })
        });
        self.shared.entries.push(Entry {
            path: config.pattern.clone(),
            label: Some(label),
            factory: Arc::new(move |_, _| {
                Ok(ComponentBox::new(ApiTokensPage::new(
                    guarded.clone(),
                    abilities.clone(),
                )))
            }),
            visible: Some(visible),
            crumb: None,
            group: None,
            skeleton: Some(RouteSkeleton::Detail),
            cluster: None,
            cluster_root: None,
            has_inner_page: false,
            clear_on_forbidden_event: false,
            badge: None,
        });
        Ok(())
    }
}

fn api_tokens_pattern(base: &str, account_links: Option<&super::AccountLinks>) -> String {
    let default = routes::join(base, API_TOKENS_SUBPATH);
    let collides_with_account = account_links
        .and_then(|links| links.profile.rsplit_once('/'))
        .map(|(account_base, _)| account_base.trim_end_matches('/'))
        .filter(|account_base| !account_base.is_empty())
        .is_some_and(|account_base| {
            default == account_base
                || default
                    .strip_prefix(account_base)
                    .is_some_and(|rest| rest.starts_with('/'))
        });
    if collides_with_account {
        routes::join(base, "tokens")
    } else {
        default
    }
}

#[cfg(test)]
mod tests {
    use super::{CatalogCheckedService, api_tokens_pattern};
    use crate::fly::account::{
        ApiTokenError, ApiTokenService, ApiTokenSummary, IssueApiTokenRequest, IssuedApiToken,
        SharedApiTokenService,
    };
    use crate::sdui::Viewer;
    use std::sync::Arc;

    struct PausedStub(Option<&'static str>);

    impl ApiTokenService for PausedStub {
        async fn list(&self, _viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
            Ok(Vec::new())
        }

        async fn issue(
            &self,
            _viewer: &Viewer,
            _request: IssueApiTokenRequest,
        ) -> Result<IssuedApiToken, ApiTokenError> {
            Err(ApiTokenError::Unavailable)
        }

        async fn revoke(&self, _viewer: &Viewer, _token_id: &str) -> Result<(), ApiTokenError> {
            Ok(())
        }

        fn token_issuance_paused_reason(&self) -> Option<&str> {
            self.0
        }
    }

    #[test]
    fn catalog_checked_service_forwards_token_issuance_paused_reason() {
        let paused = CatalogCheckedService {
            inner: SharedApiTokenService::new(PausedStub(Some("maintenance"))),
            abilities: Arc::from([]),
        };
        assert_eq!(paused.token_issuance_paused_reason(), Some("maintenance"));

        let active = CatalogCheckedService {
            inner: SharedApiTokenService::new(PausedStub(None)),
            abilities: Arc::from([]),
        };
        assert_eq!(active.token_issuance_paused_reason(), None);
    }

    #[test]
    fn root_panel_avoids_account_tokens_route_collision() {
        let make_links = |base: &str| crate::fly::panel::AccountLinks {
            profile: format!("{base}/profile"),
            sessions: format!("{base}/sessions"),
            logout: format!("{base}/logout"),
            tenant: format!("{base}/tenant"),
            stop_impersonating: format!("{base}/stop-impersonating"),
        };
        let account_links = make_links("/account");
        assert_eq!(
            api_tokens_pattern("/admin", Some(&account_links)),
            "/admin/account/tokens"
        );
        assert_eq!(api_tokens_pattern("/", Some(&account_links)), "/tokens");
        assert_eq!(api_tokens_pattern("/", None), "/account/tokens");
        let custom_links = make_links("/auth");
        assert_eq!(
            api_tokens_pattern("/", Some(&custom_links)),
            "/account/tokens"
        );
    }
}
