use super::service::Directory;
use crate::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use axum::{
    body::Body,
    extract::Extension,
    http::{header, Request, StatusCode},
    routing::get,
    Json, Router,
};
use kxed_core::{
    testing::{PluginHarness, RunningPluginHarness},
    RequestContext,
};
use kxed_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext, Viewer,
};
use kxed_livecell_fly::Panel;
use kxed_plugin_auth::{AuthPlugin, AuthStore, MemoryAuthStore};
use kxed_plugin_session::SessionPlugin;
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

pub(super) struct Fixture {
    pub running: RunningPluginHarness,
    pub accounts: Arc<FlyAccounts>,
    pub directory: Arc<Directory>,
    pub browser: Browser,
}

pub(super) struct Browser {
    pub router: Router,
    pub cookie: Option<String>,
}

pub(super) struct Reply {
    pub status: StatusCode,
    pub html: String,
    pub location: Option<String>,
    pub retry_after: Option<String>,
}

impl Fixture {
    pub async fn boot() -> Self {
        Self::with_auth_capacity(256).await
    }

    pub async fn with_auth_capacity(capacity: usize) -> Self {
        Self::with_auth_store(Arc::new(MemoryAuthStore::new(capacity).unwrap())).await
    }

    pub async fn with_auth_store(store: Arc<dyn AuthStore>) -> Self {
        let directory = Arc::new(Directory::default());
        let accounts =
            Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory.clone()).unwrap());
        let livecell = LivecellPlugin::new();
        Panel::new("admin", "/t/{tenant}", accounts.clone())
            .tenant_parameter("tenant")
            .page("work", "Workbench", || Workbench)
            .register(&livecell.runtime())
            .unwrap();
        let running = PluginHarness::new()
            .config_override("audit.actor_id_type", "varchar")
            .config_override("auth.default_policy", "anonymous")
            .plugin(SessionPlugin::new())
            .plugin(
                AuthPlugin::new()
                    .with_store(store, accounts.clone())
                    .with_sessions(),
            )
            .plugin(FlyAccountPlugin::new(accounts.clone()))
            .plugin(livecell)
            .boot_http(Router::new().route("/who", get(who)), None)
            .await
            .unwrap();
        let browser = Browser {
            router: running.http().unwrap(),
            cookie: None,
        };
        Self {
            running,
            accounts,
            directory,
            browser,
        }
    }

    pub async fn viewer(&mut self) -> Viewer {
        let reply = self.browser.get("/who").await;
        let value: serde_json::Value = serde_json::from_str(&reply.html).unwrap();
        let mut viewer = Viewer::authenticated(value["subject"].as_str().unwrap())
            .with_guard(value["guard"].as_str().unwrap())
            .with_auth_session(value["session"].as_str().unwrap());
        if let Some(tenant) = value["tenant"].as_str() {
            viewer = viewer.with_tenant(tenant);
        }
        viewer
    }
}

impl Browser {
    pub async fn get(&mut self, path: &str) -> Reply {
        self.request("GET", path, String::new()).await
    }

    pub async fn post(&mut self, path: &str, csrf: &str, fields: &[(&str, &str)]) -> Reply {
        let mut pairs = vec![format!("csrf={}", encode(csrf))];
        pairs.extend(
            fields
                .iter()
                .map(|(name, value)| format!("{}={}", encode(name), encode(value))),
        );
        self.request("POST", path, pairs.join("&")).await
    }

    pub async fn login(&mut self) -> Reply {
        let page = self.get("/account/login").await;
        self.post(
            "/account/login",
            &page.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await
    }

    async fn request(&mut self, method: &str, path: &str, body: String) -> Reply {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(cookie) = &self.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if method == "POST" {
            request = request.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        if let Some(cookie) = response.headers().get(header::SET_COOKIE) {
            self.cookie = Some(
                cookie
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string(),
            );
        }
        let status = response.status();
        let location = response
            .headers()
            .get(header::LOCATION)
            .map(|value| value.to_str().unwrap().to_string());
        let retry_after = response
            .headers()
            .get(header::RETRY_AFTER)
            .map(|value| value.to_str().unwrap().to_string());
        if path.starts_with("/account/") {
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        Reply {
            status,
            location,
            retry_after,
            html: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }
}

impl Reply {
    pub fn csrf(&self) -> String {
        self.html
            .split("<input")
            .filter_map(|part| part.split_once('>'))
            .map(|(tag, _)| tag)
            .find(|tag| tag.contains("name=\"csrf\""))
            .expect("CSRF input")
            .split_once("value=\"")
            .expect("CSRF value")
            .1
            .split('"')
            .next()
            .unwrap()
            .to_string()
    }
}

fn encode(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

async fn who(Extension(context): Extension<RequestContext>) -> Json<serde_json::Value> {
    Json(match context.identity() {
        Some(identity) => {
            json!({"guard": identity.guard().as_str(), "subject": identity.subject(), "tenant": identity.tenant(), "session": identity.auth_session()})
        }
        None => json!({"subject": null}),
    })
}

struct Workbench;

impl LiveComponent for Workbench {
    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }
    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("Account-protected workbench")
    }
}
