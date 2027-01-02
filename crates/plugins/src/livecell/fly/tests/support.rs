use super::service::Directory;
use crate::auth::{AuthObserver, AuthPlugin, AuthStore, MemoryAuthStore};
use crate::livecell::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts, LivecellPlugin, Tenancy};
use crate::session::{Session, SessionPlugin};
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::extract::Extension;
use kxed_core::http::extract::Json;
use kxed_core::http::router::get;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::{
    AppCtx, RequestContext,
    testing::{PluginHarness, RunningPluginHarness},
};
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::i18n::Builtin;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSsr, Viewer,
};
use serde_json::json;
use std::sync::Arc;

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

    pub async fn single_tenant() -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let harness = PluginHarness::new().config_override("fly.accounts.tenancy", "single");
        Self::assemble(
            store,
            LivecellPlugin::new(),
            harness,
            |auth| auth,
            |fly| fly.with_tenancy(Tenancy::Single),
        )
        .await
    }

    pub async fn single_tenant_with_require_totp(policy: serde_json::Value) -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let harness = PluginHarness::new()
            .config_override("fly.accounts.tenancy", "single")
            .config_override("fly.accounts.require_totp", policy);
        Self::assemble(
            store,
            LivecellPlugin::new(),
            harness,
            |auth| auth,
            |fly| fly.with_tenancy(Tenancy::Single),
        )
        .await
    }

    pub async fn with_auth_capacity(capacity: usize) -> Self {
        Self::with_auth_store(Arc::new(MemoryAuthStore::new(capacity).unwrap())).await
    }

    pub async fn with_auth_store(store: impl AuthStore) -> Self {
        let livecell = LivecellPlugin::new();
        Self::assemble(
            store,
            livecell,
            PluginHarness::new(),
            |auth| auth,
            |fly| fly,
        )
        .await
    }

    /// 打开自助注册页；`Directory` 没有覆写 `AccountService::register`。
    pub async fn registering() -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let (livecell, harness) = (LivecellPlugin::new(), PluginHarness::new());
        let open = FlyAccountPlugin::with_registration;
        Self::assemble(store, livecell, harness, |auth| auth, open).await
    }

    pub async fn with_livecell(livecell: LivecellPlugin) -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        Self::assemble(
            store,
            livecell,
            PluginHarness::new(),
            |auth| auth,
            |fly| fly,
        )
        .await
    }

    /// 登录页带应用给的说明。
    pub async fn with_login_subheading(text: &'static str) -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let (livecell, harness) = (LivecellPlugin::new(), PluginHarness::new());
        let fly = move |fly: FlyAccountPlugin| fly.with_login_subheading(text);
        Self::assemble(store, livecell, harness, |auth| auth, fly).await
    }

    /// 启用 Passkey（使用内存 PasskeyStore）做端到端 HTTP 集成测试。
    pub async fn with_passkeys(passkey_store: crate::auth::MemoryPasskeyStore) -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let (livecell, harness) = (LivecellPlugin::new(), PluginHarness::new());
        let config = crate::auth::PasskeyConfig::new("localhost", "http://localhost:8080")
            .with_rp_name("kxed test");
        let fly = move |fly: FlyAccountPlugin| {
            fly.with_passkeys(config, passkey_store)
                .expect("valid passkey test config")
        };
        Self::assemble(store, livecell, harness, |auth| auth, fly).await
    }

    /// 认证事件交给 `observer`；带 `app.key`，JSON 两步登录能签 challenge。
    pub async fn observed(observer: impl AuthObserver) -> Self {
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        let app_key =
            "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
                .to_owned();
        let harness = PluginHarness::new().config_override("app.key", app_key.as_str());
        let observe = |auth: AuthPlugin| auth.with_observer(observer);
        Self::assemble(store, LivecellPlugin::new(), harness, observe, |fly| fly).await
    }

    /// 后台在 en 与 zh-CN 之间协商，目录只有 SDUI 与 Fly 的内置文案。
    pub async fn new_localized() -> Self {
        Self::localized_with(&Builtin::new(&[]).unwrap(), &["en", "zh-CN"]).await
    }

    /// 应用文案经 `with_messages` 交入，`supported` 是可协商的语言。
    pub async fn localized_with(messages: &Builtin, supported: &[&str]) -> Self {
        let livecell = LivecellPlugin::new().with_messages(messages).unwrap();
        let harness = PluginHarness::new().config_override("i18n.supported", json!(supported));
        let store = Arc::new(MemoryAuthStore::new(256).unwrap());
        Self::assemble(store, livecell, harness, |auth| auth, |fly| fly).await
    }

    async fn assemble(
        store: impl AuthStore,
        livecell: LivecellPlugin,
        harness: PluginHarness,
        observe: impl FnOnce(AuthPlugin) -> AuthPlugin,
        fly: impl FnOnce(FlyAccountPlugin) -> FlyAccountPlugin,
    ) -> Self {
        Box::pin(Self::assemble_inner(store, livecell, harness, observe, fly)).await
    }

    async fn assemble_inner(
        store: impl AuthStore,
        livecell: LivecellPlugin,
        harness: PluginHarness,
        observe: impl FnOnce(AuthPlugin) -> AuthPlugin,
        fly: impl FnOnce(FlyAccountPlugin) -> FlyAccountPlugin,
    ) -> Self {
        let directory = Arc::new(Directory::default());
        let accounts =
            Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory.clone()).unwrap());
        Panel::new("admin", "/t/{tenant}", accounts.clone())
            .tenant_parameter("tenant")
            .page("work", "Workbench", || Workbench)
            .register(&livecell.runtime())
            .unwrap();
        let running = harness
            .config_override("audit.actor_id_type", "varchar")
            .config_override("auth.default_policy", "anonymous")
            .plugin(SessionPlugin::new())
            .plugin(observe(
                AuthPlugin::new()
                    .with_store(store, accounts.clone())
                    .with_sessions(),
            ))
            .plugin(fly(
                FlyAccountPlugin::new(accounts.clone()).with_tenancy(Tenancy::Multi)
            ))
            .plugin(livecell)
            .boot_http(
                Router::new()
                    .route("/who", get(who))
                    .route("/take-reauth", get(take_reauth))
                    .route("/expire-challenge", get(expire_challenge)),
                None,
            )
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

    /// 带 `Accept-Language` 的 GET，模拟浏览器语言设置。
    pub async fn get_in(&mut self, path: &str, language: &str) -> Reply {
        let headers = [(header::ACCEPT_LANGUAGE, language)];
        self.send("GET", path, String::new(), &headers).await
    }

    /// 浏览器地址栏整页打开：带 `Accept: text/html`。
    pub async fn open(&mut self, path: &str) -> Reply {
        let headers = [(header::ACCEPT, "text/html,application/xhtml+xml")];
        self.send("GET", path, String::new(), &headers).await
    }

    pub async fn post(&mut self, path: &str, csrf: &str, fields: &[(&str, &str)]) -> Reply {
        self.request("POST", path, form_body(csrf, fields)).await
    }

    /// 带 `Accept-Language` 的表单提交。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub async fn post_in(
        &mut self,
        path: &str,
        csrf: &str,
        fields: &[(&str, &str)],
        language: &str,
    ) -> Reply {
        let headers = [(header::ACCEPT_LANGUAGE, language)];
        self.send("POST", path, form_body(csrf, fields), &headers)
            .await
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
        self.send(method, path, body, &[]).await
    }

    async fn send(
        &mut self,
        method: &str,
        path: &str,
        body: String,
        headers: &[(header::HeaderName, &str)],
    ) -> Reply {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(cookie) = &self.cookie {
            request = request.header(header::COOKIE, cookie);
        }
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        if method == "POST" {
            request = request.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        }
        let response = self
            .router
            .clone()
            .call_oneshot(request.body(Body::from(body)).unwrap())
            .await;
        for set in response.headers().get_all(header::SET_COOKIE) {
            let pair = set.to_str().unwrap().split(';').next().unwrap();
            let name = pair.split('=').next().unwrap();
            let mut jar: Vec<&str> = self.cookie.as_deref().map_or_else(Vec::new, |jar| {
                jar.split("; ")
                    .filter(|kept| kept.split('=').next() != Some(name))
                    .collect()
            });
            jar.push(pair);
            self.cookie = Some(jar.join("; "));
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
        let bytes = kxed_core::http::body::to_bytes(response.into_body(), 1024 * 1024)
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

fn form_body(csrf: &str, fields: &[(&str, &str)]) -> String {
    let mut pairs = vec![format!("csrf={}", encode(csrf))];
    pairs.extend(
        fields
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value))),
    );
    pairs.join("&")
}

fn encode(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

async fn take_reauth(ctx: AppCtx, session: Session) -> Json<bool> {
    let viewer = ctx.viewer().unwrap();
    let sid = viewer.auth_session().expect("signed-in session");
    let completed = ctx
        .fly_accounts()
        .unwrap()
        .take_reauth_completed(&session, sid)
        .await;
    Json(completed.as_deref() == Some(sid))
}

async fn who(Extension(ctx): Extension<RequestContext>) -> Json<serde_json::Value> {
    Json(match ctx.identity() {
        Some(identity) => {
            json!({"guard": identity.guard().as_str(), "subject": identity.subject(), "tenant": identity.tenant(), "session": identity.auth_session()})
        }
        None => json!({"subject": null}),
    })
}

/// 将 session 里待完成挑战的到期时刻置为 0，用例不必等 `challenge_lifetime` 的真实时钟。
async fn expire_challenge(session: Session) -> StatusCode {
    let key = crate::livecell::fly::session::PENDING_KEY;
    let Some(mut pending) = session.get_value(key).await.unwrap() else {
        return StatusCode::NOT_FOUND;
    };
    pending["expires_at"] = json!(0);
    session.insert_value(key, pending).await.unwrap();
    session.save().await.unwrap();
    StatusCode::NO_CONTENT
}

struct Workbench;

impl LiveComponent for Workbench {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "Account-protected workbench"
    }
}
