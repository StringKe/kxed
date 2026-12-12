//! 账户中心个人 API Token（PAT）原生 HTTP 端到端集成测试：默认关闭零影响、CSRF 防护、白名单校验、一次性明文与刷新不泄露、真 Bearer Token 调受保护接口与吊销后立即 401、防自毁 Cookie 会话以及 AuthObserver 审计事件。

mod cases;
mod pause_cases;
mod ui_cases;

use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthEvent, AuthObserver, AuthPlugin, AuthSessions, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::extract::Extension;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, RequestContext};
use kxed_livecell::fly::account::AbilityOption;
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::mpsc;

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("Workbench");
    }
}

struct EventRecorder(mpsc::UnboundedSender<(String, String, Option<String>)>);

impl AuthObserver for EventRecorder {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let detail = match event {
            AuthEvent::TokenIssued { device, .. } => Some(device.clone()),
            AuthEvent::Revoked { revoked, .. } => Some(revoked.to_string()),
            _ => None,
        };
        let _ = self.0.send((
            event.action().to_owned(),
            event.actor().id().unwrap_or_default().to_owned(),
            detail,
        ));
        Ok(())
    }
}

type EventStream = mpsc::UnboundedReceiver<(String, String, Option<String>)>;

async fn recv_event(events: &mut EventStream) -> (String, String, Option<String>) {
    tokio::time::timeout(EVENT_LIMIT, events.recv())
        .await
        .expect("auth event within EVENT_LIMIT")
        .expect("observer channel open")
}

fn catalog() -> Vec<AbilityOption> {
    vec![
        AbilityOption::new("reports:read", "Read reports", "Read aggregated reports"),
        AbilityOption::new("events:write", "Write events", "Send ingestion events"),
    ]
}

async fn require_ability(
    ctx: AppCtx,
    request: RequestContext,
    ability: &'static str,
) -> Result<&'static str, AppErr> {
    let identity = request.identity().ok_or_else(AppErr::unauthorized)?;
    let sessions = ctx.require_state::<AuthSessions>()?;
    if sessions
        .allows(&identity, ability)
        .await
        .map_err(|_| AppErr::unauthorized())?
    {
        Ok("ok")
    } else {
        Err(AppErr::forbidden())
    }
}

async fn protected_reports(
    ctx: AppCtx,
    Extension(req): Extension<RequestContext>,
) -> Result<&'static str, AppErr> {
    require_ability(ctx, req, "reports:read").await
}

async fn protected_admin_delete(
    ctx: AppCtx,
    Extension(req): Extension<RequestContext>,
) -> Result<&'static str, AppErr> {
    require_ability(ctx, req, "admin:delete").await
}

async fn boot(enable_pat: bool) -> (RunningPluginHarness, Arc<FlyAccounts>, Browser, EventStream) {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    let mut panel = Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || Work);
    if enable_pat {
        panel = panel.with_api_tokens(catalog());
    }
    panel.register(&livecell.runtime()).unwrap();

    let (tx, rx) = mpsc::unbounded_channel();
    let mut fly = FlyAccountPlugin::new(accounts.clone());
    if enable_pat {
        fly = fly.with_api_tokens(catalog());
    }
    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions()
                .with_observer(EventRecorder(tx)),
        )
        .plugin(fly)
        .plugin(livecell)
        .boot_http(
            Router::new()
                .route("/api/reports", get(protected_reports))
                .route("/api/admin-delete", get(protected_admin_delete)),
            None,
        )
        .await
        .unwrap();
    let browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    (running, accounts, browser, rx)
}

fn extract_token(html: &str) -> String {
    let marker = "data-livecell-copy=\"";
    let start = html.find(marker).expect("copy button with token") + marker.len();
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

fn extract_hidden(html: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\"");
    let at = html
        .find(&needle)
        .unwrap_or_else(|| panic!("{name} not in html: {html}"));
    let tag_start = html[..at].rfind('<').unwrap();
    let tag_end = at + html[at..].find('>').unwrap();
    let tag = &html[tag_start..tag_end];
    let val_marker = "value=\"";
    let start = tag.find(val_marker).unwrap() + val_marker.len();
    let end = tag[start..].find('"').unwrap();
    tag[start..start + end].to_owned()
}
