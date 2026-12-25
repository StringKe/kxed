//! 无侧栏独立应用启动器页（`AppLayout` 静态文档）：面向全员的跨应用入口卡片页，
//! 支持中/英/印三语内置词典、按 `FlyAccounts` 真实 `Authorizer` 裁决过滤可见应用、以及严格生产模式禁回环 URL 降级展示。

mod render;

use super::pages::sign_in_again;
use super::words::Words;
use super::{Failure, forms, protected};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use kxed_core::http::HeaderMap;
use kxed_core::http::Router;
use kxed_core::http::extract::State;
use kxed_core::http::response::{Html, IntoResponse, Response};
use kxed_core::http::router::get;
use kxed_livecell::Language;
use kxed_livecell::fly::{AppLink, PanelAccess};
use kxed_livecell::sdui::{Viewer, ViewerProfile};
use std::sync::Arc;

/// 应用启动器单张应用卡片模型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppLauncherCard {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub url: String,
    pub category: Option<String>,
    pub badge: Option<String>,
    pub icon_html: Option<String>,
}

impl AppLauncherCard {
    pub fn new(slug: impl Into<String>, name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            slug: slug.into(),
            name: name.into(),
            description: None,
            url: url.into(),
            category: None,
            badge: None,
            icon_html: None,
        }
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = non_empty(description.into());
        self
    }

    #[must_use]
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = non_empty(category.into());
        self
    }

    #[must_use]
    pub fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = non_empty(badge.into());
        self
    }

    #[must_use]
    pub fn with_icon_html(mut self, icon_html: impl Into<String>) -> Self {
        self.icon_html = non_empty(icon_html.into());
        self
    }
}

impl From<&AppLink> for AppLauncherCard {
    fn from(link: &AppLink) -> Self {
        let slug = link
            .slug_text()
            .map(str::to_owned)
            .unwrap_or_else(|| link.name().to_owned());
        Self {
            slug,
            name: link.name().to_owned(),
            description: link.description_text().map(str::to_owned),
            url: link.url().to_owned(),
            category: link.category_text().map(str::to_owned),
            badge: None,
            icon_html: link.icon_html().map(|raw| raw.0.clone()),
        }
    }
}

/// 独立无侧栏应用启动器页配置。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct AppLauncherConfig {
    pub path: String,
    pub brand: Option<String>,
    pub brand_logo_html: Option<String>,
    pub heading: Option<String>,
    pub subheading: Option<String>,
    pub console_url: Option<String>,
    pub console_label: Option<String>,
    pub strict_production_urls: bool,
}

impl Default for AppLauncherConfig {
    fn default() -> Self {
        Self {
            path: "/".to_owned(),
            brand: None,
            brand_logo_html: None,
            heading: None,
            subheading: None,
            console_url: None,
            console_label: None,
            strict_production_urls: false,
        }
    }
}

impl AppLauncherConfig {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = normalize_launcher_path(&path.into());
        self
    }

    #[must_use]
    pub fn with_brand(mut self, brand: impl Into<String>) -> Self {
        self.brand = non_empty(brand.into());
        self
    }

    #[must_use]
    pub fn with_brand_logo_html(mut self, logo_html: impl Into<String>) -> Self {
        self.brand_logo_html = non_empty(logo_html.into());
        self
    }

    #[must_use]
    pub fn with_heading(mut self, heading: impl Into<String>) -> Self {
        self.heading = non_empty(heading.into());
        self
    }

    #[must_use]
    pub fn with_subheading(mut self, subheading: impl Into<String>) -> Self {
        self.subheading = non_empty(subheading.into());
        self
    }

    #[must_use]
    pub fn with_console_url(mut self, url: impl Into<String>) -> Self {
        self.console_url = non_empty(url.into());
        self
    }

    #[must_use]
    pub fn with_console_label(mut self, label: impl Into<String>) -> Self {
        self.console_label = non_empty(label.into());
        self
    }

    #[must_use]
    pub fn with_strict_production_urls(mut self, strict: bool) -> Self {
        self.strict_production_urls = strict;
        self
    }
}

/// 渲染独立无侧栏应用启动器整页 HTML（按 `Language` 自动选择中/英/印三语内置文案）。
pub fn render_app_launcher_html(
    language: &Language,
    viewer: &Viewer,
    cards: &[AppLauncherCard],
    config: &AppLauncherConfig,
    accounts_base: &str,
    csrf_token: Option<&str>,
) -> String {
    let words = Words::from_language(language.clone());
    let profile = ViewerProfile {
        display_name: viewer.subject().map(str::to_owned),
        ..ViewerProfile::default()
    };
    render::render_launcher_document(
        &words,
        None,
        viewer,
        &profile,
        cards,
        config,
        accounts_base,
        csrf_token,
    )
}

/// 构造挂载无侧栏应用启动器页的 `kxed_core::http::Router`：强制登录态与 `Cache-Control: no-store`，
/// 按 `FlyAccounts` 的真实 `Authorizer` 仅渲染当前用户有权访问的应用卡片。
pub fn app_launcher_router(accounts: FlyAccounts, config: AppLauncherConfig) -> Router {
    let route_path = normalize_launcher_path(&config.path);
    let state = Arc::new(LauncherState {
        accounts: Arc::new(accounts),
        config,
        route_path: route_path.clone(),
    });
    Router::new()
        .route(&route_path, get(launcher_page))
        .with_state(state)
}

struct LauncherState {
    accounts: Arc<FlyAccounts>,
    config: AppLauncherConfig,
    route_path: String,
}

async fn launcher_page(
    State(state): State<Arc<LauncherState>>,
    session: Session,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let Some(viewer) = state
        .accounts
        .current_with_headers(&session, &headers)
        .await?
    else {
        return Ok(sign_in_again(
            &state.accounts,
            Some(state.route_path.as_str()),
            &headers,
        ));
    };

    let words = Words::negotiate(&state.accounts, &headers);
    let profile = match state.accounts.resolve_account_profile(&viewer).await {
        Ok(account) => ViewerProfile {
            display_name: non_empty(account.display_name).or_else(|| non_empty(account.identifier)),
            ..ViewerProfile::default()
        },
        Err(kxed_livecell::fly::account::AccountError::SignedOut) => {
            return Ok(sign_in_again(
                &state.accounts,
                Some(state.route_path.as_str()),
                &headers,
            ));
        }
        Err(_) => ViewerProfile {
            display_name: viewer.subject().map(str::to_owned),
            ..ViewerProfile::default()
        },
    };

    let accessible = state.accounts.accessible_apps(&viewer).await;
    let cards: Vec<AppLauncherCard> = accessible.iter().map(AppLauncherCard::from).collect();
    let csrf = forms::csrf(&session).await.ok();
    let html = render::render_launcher_document(
        &words,
        Some(&state.accounts),
        &viewer,
        &profile,
        &cards,
        &state.config,
        state.accounts.base(),
        csrf.as_deref(),
    );
    Ok(protected(Html(html).into_response()))
}

pub(super) fn normalize_launcher_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_owned();
    }
    let prefixed = if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    };
    prefixed.trim_end_matches('/').to_owned()
}

fn non_empty(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
