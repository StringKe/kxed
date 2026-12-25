use crate::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use crate::livecell::LivecellPlugin;
use crate::session::{Session, SessionPlugin};
use kxed_core::RequestContext;
use kxed_core::audit::{Actor, current_actor};
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::extract::Path;
use kxed_core::http::router::get;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, RenderCtx, RenderSsr, UploadHandler, UploadedFile,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub(super) const PAGES: [&str; 5] = [
    "/desk",
    "/desk/other",
    "/admin",
    "/admin/other",
    "/{area}/overview",
];

/// 组件与上传 handler 各自记下运行时的审计操作者，被拒的请求不会留下记录。
pub(super) type Seen = Arc<Mutex<Vec<Actor>>>;

type FormContext = Arc<Mutex<Option<(bool, bool)>>>;

struct Probe(Seen, FormContext);

impl LiveComponent for Probe {
    async fn mount(&mut self, ctx: &mut kxed_livecell::MountCtx<'_>) -> kxed_livecell::LiveResult {
        let viewer = ctx.viewer();
        *self.1.lock().unwrap() = Some((
            viewer.is_authenticated(),
            viewer.csrf_token().is_some_and(|value| !value.is_empty()),
        ));
        Ok(())
    }

    async fn event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        self.0.lock().unwrap().push(current_actor());
        if let Some(url) = event.payload["url"].as_str() {
            ctx.navigate(url);
        }
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "probe"
    }
}

/// 置位后 admin guard 的认证存储报不可用。
#[derive(Default)]
pub(super) struct Outage(pub AtomicBool);

impl AuthSessionValidator for Outage {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        if self.0.load(Ordering::SeqCst) {
            Err(AuthError::Unavailable)
        } else {
            Ok(true)
        }
    }
}

pub(super) struct Fixture {
    pub running: RunningPluginHarness,
    pub browser: Browser,
    pub seen: Seen,
    pub outage: Arc<Outage>,
    pub form_context: FormContext,
}

impl Fixture {
    pub async fn boot(harness: PluginHarness) -> Self {
        let seen = Seen::default();
        let form_context = FormContext::default();
        let livecell = LivecellPlugin::new();
        let runtime = livecell.runtime();
        for path in PAGES {
            let seen = seen.clone();
            let mounted = form_context.clone();
            runtime
                .page(path, move || Probe(seen.clone(), mounted.clone()))
                .unwrap();
        }
        let uploads = seen.clone();
        runtime.set_upload_handler(UploadHandler::new(move |request| {
            uploads.lock().unwrap().push(current_actor());
            async move {
                Ok(UploadedFile {
                    token: "stored".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        }));
        let outage = Arc::new(Outage::default());
        let admin = AuthGuard::new("admin")
            .unwrap()
            .with_store(MemoryAuthStore::new(16).unwrap(), outage.clone())
            .with_sessions();
        let running = harness
            .config_override("auth.default_policy", "anonymous")
            .config_override(
                "auth.guard_paths",
                json!([{"prefix": "/admin", "guard": "admin"}]),
            )
            .plugin(SessionPlugin::new())
            .plugin(
                AuthPlugin::new()
                    .with_store(
                        MemoryAuthStore::new(16).unwrap(),
                        Arc::new(Outage::default()),
                    )
                    .with_sessions()
                    .guard(admin),
            )
            .plugin(livecell)
            .boot_http(
                Router::new().route("/login/{guard}/{subject}", get(login)),
                None,
            )
            .await
            .unwrap();
        let browser = Browser {
            router: running.http().unwrap(),
            cookies: BTreeMap::new(),
        };
        Self {
            running,
            browser,
            seen,
            outage,
            form_context,
        }
    }

    pub fn actors(&self) -> Vec<Actor> {
        self.seen.lock().unwrap().clone()
    }
}

async fn login(
    Path((guard, subject)): Path<(String, String)>,
    ctx: RequestContext,
    session: Session,
) -> &'static str {
    let sessions = ctx
        .state::<AuthGuards>()
        .unwrap()
        .get(&guard)
        .unwrap()
        .clone();
    sessions
        .login(
            &session,
            AuthPrincipal::new(subject),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    "ok"
}

pub(super) struct Browser {
    router: Router,
    cookies: BTreeMap<String, String>,
}

pub(super) struct Page {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub guard: String,
}

impl Browser {
    pub async fn login(&mut self, guard: &str, subject: &str) {
        let (status, _) = self
            .send(
                Request::get(format!("/login/{guard}/{subject}")),
                Body::empty(),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    pub async fn open(&mut self, path: &str) -> Page {
        let (status, html) = self.send(Request::get(path), Body::empty()).await;
        assert_eq!(status, StatusCode::OK, "{html}");
        let attribute = |name: &str| {
            let start = html
                .find(&format!("{name}=\""))
                .unwrap_or_else(|| panic!("{name} in {html}"))
                + name.len()
                + 2;
            html[start..].split('"').next().unwrap().to_string()
        };
        Page {
            page: attribute("data-livecell-page"),
            connection: attribute("data-livecell-connection"),
            csrf: attribute("data-livecell-csrf"),
            guard: attribute("data-livecell-guard"),
        }
    }

    /// `guard` 为 `None` 时省略字段，模拟未携带 `guard` 字段的请求。
    pub async fn command(
        &mut self,
        page: &Page,
        guard: Option<&str>,
        kind: &str,
        target: &str,
        url: Option<&str>,
    ) -> (StatusCode, Value) {
        self.command_with("POST", page, guard, kind, target, url)
            .await
    }

    pub async fn command_with(
        &mut self,
        method: &str,
        page: &Page,
        guard: Option<&str>,
        kind: &str,
        target: &str,
        url: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut message = json!({
            "version": 1, "connection": page.connection, "page": page.page, "csrf": page.csrf,
            "revision": 0, "event_id": format!("{kind}-{target}-{guard:?}"), "kind": kind, "target": target,
        });
        if kind == "event" {
            message["calls"] = json!([{"method": target, "params": [{"url": url}]}]);
        }
        if let Some(guard) = guard {
            message["guard"] = json!(guard);
        }
        let request = Request::builder()
            .method(method)
            .uri("/_livecell")
            .header(header::CONTENT_TYPE, "application/json");
        let (status, body) = self.send(request, Body::from(message.to_string())).await;
        (
            status,
            serde_json::from_str(&body).unwrap_or(Value::String(body)),
        )
    }

    pub async fn upload(&mut self, page: &Page, guard: Option<&str>) -> StatusCode {
        let mut request = Request::post("/_livecell/upload")
            .header("x-kxed-page", &page.page)
            .header("x-kxed-connection", &page.connection)
            .header("x-kxed-csrf", &page.csrf)
            .header("x-kxed-revision", "0")
            .header("x-kxed-upload-field", "field%3Afile")
            .header("x-kxed-upload-name", "a.txt")
            .header(header::CONTENT_LENGTH, "3");
        if let Some(guard) = guard {
            request = request.header("x-kxed-guard", guard);
        }
        self.send(request, Body::from("abc")).await.0
    }

    async fn send(
        &mut self,
        mut request: kxed_core::http::request::Builder,
        body: Body,
    ) -> (StatusCode, String) {
        if !self.cookies.is_empty() {
            let jar = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>();
            request = request.header(header::COOKIE, jar.join("; "));
        }
        let response = self
            .router
            .clone()
            .call_oneshot(request.body(body).unwrap())
            .await;
        for cookie in response.headers().get_all(header::SET_COOKIE) {
            let pair = cookie.to_str().unwrap().split(';').next().unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            self.cookies.insert(name.to_string(), value.to_string());
        }
        let status = response.status();
        let bytes = kxed_core::http::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }
}
