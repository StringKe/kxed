//! 场景 D：无 Fabric 集群双 `web` 进程 Livecell 故障切换恢复（验证 `livecell.recovery = auto` 自动启用并原地恢复表单态）。

use crate::support::{ADDR_FILE_ENV, EVENT_LIMIT, http_request, spawn_service_process, sqlite_url};
use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livecell::sdui::{SchemaRender, TextInput};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin, MountCtx,
    RenderCtx, RenderSsr,
};
use kxed::prelude::*;
use kxed::view::view;
use serde_json::{Value, json};
use std::path::Path;

const CHILD_ENTRY: &str = "livecell_failover::child_livecell_web";
const DB_ENV: &str = "KXED_TEST_LC_DB_URL";
/// 64 字节高熵测试用 `app.key`（标准 base64），两台无 Fabric 的 `web` 进程共享同一密钥。
const SHARED_APP_KEY: &str =
    "ERMzF/oh5X0bfssWaTk9vOlp5tEYlaOpl4hbSjsODL1s9+KMHHl9qlUN5DHxjQMRMDqXOZ3Szvw9rnECyB7u1A==";

#[derive(Default)]
struct FailoverForm {
    title: String,
    note: String,
}

impl LiveComponent for FailoverForm {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:title" => {
                self.title = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                Ok(())
            }
            "field:note" => {
                self.note = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                Ok(())
            }
            "save" => {
                let store = ctx.field_store();
                let title = store
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.title);
                let note = store
                    .get("note")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.note);
                ctx.return_value(json!({
                    "title": title,
                    "note": note,
                    "pid": std::process::id(),
                }));
                Ok(())
            }
            _ => Err(LiveError::not_found("unknown event")),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let title_input = ctx.render(
            TextInput::make("title")
                .label("Title")
                .value(&self.title)
                .live(),
        );
        let note_input = ctx.render(
            TextInput::make("note")
                .label("Note")
                .value(&self.note)
                .live(),
        );
        let id = ctx.component_id();
        view! {
            <section data-livecell-id={id}>
                {title_input}
                {note_input}
            </section>
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry for role_split_processes livecell_failover scenario"]
async fn child_livecell_web() {
    let db_url = std::env::var(DB_ENV).expect("DB_ENV");
    let addr_file = std::env::var(ADDR_FILE_ENV).expect("ADDR_FILE_ENV");

    // 故意不配置 fabric.seeds / expected_nodes，也不显式改写 livecell.recovery（保持默认 auto）。
    let loader = ConfigLoader::testing()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.addr_file", addr_file.as_str())
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("app.key", SHARED_APP_KEY)
        .unwrap()
        .with_override("tasks.storage.url", db_url.as_str())
        .unwrap();

    let plugin = LivecellPlugin::new()
        .page("/form", FailoverForm::default)
        .expect("register /form");

    App::new()
        .without_logging()
        .config(loader)
        .plugin(plugin)
        .run()
        .await
        .expect("child livecell web run");
}

struct MountedPageTokens {
    connection: String,
    page: String,
    csrf: String,
}

impl MountedPageTokens {
    fn parse(html: &str) -> Self {
        Self {
            connection: html_attr(html, "data-livecell-connection"),
            page: html_attr(html, "data-livecell-page"),
            csrf: html_attr(html, "data-livecell-csrf"),
        }
    }
}

fn html_attr(html: &str, name: &str) -> String {
    let prefix = format!("{name}=\"");
    let rest = html
        .split_once(&prefix)
        .unwrap_or_else(|| panic!("missing attribute `{name}` in html: {html}"))
        .1;
    rest.split_once('"')
        .expect("closing quote for attribute")
        .0
        .to_owned()
}

async fn spawn_web(dir: &Path, name: &str, db: &Path) -> crate::support::ProcessGuard {
    spawn_service_process(CHILD_ENTRY, name, dir, &[(DB_ENV, sqlite_url(db))]).await
}

/// 场景 D：无 Fabric 集群下启动 `web-1` 与 `web-2`（共享 `app.key`、`livecell.recovery = auto`）。
/// 依赖 `livecell-recovery` 修复后，`web-1` SIGTERM 停机后携带原 page/form 快照切到 `web-2`，
/// `connect` 返回 `Effect::Remount { reason: gone }`，`remount` 原地重建并恢复表单态。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenario_d_two_web_processes_recover_livecell_form_without_fabric() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("livecell_tasks.sqlite");

    let web1 = spawn_web(dir.path(), "lc-web-1", &db).await;
    let web2 = spawn_web(dir.path(), "lc-web-2", &db).await;
    assert_ne!(web1.pid(), web2.pid());

    // 1. 在 `web-1` 挂载表单页并验证 `livecell.recovery = auto` 已自动产出 `data-livecell-restore`。
    let initial = http_request(web1.http(), "GET", "/form", None, None).await;
    assert_eq!(initial.status, 200, "GET /form: {}", initial.body);
    assert!(
        initial
            .body
            .contains("data-livecell-restore=\"field:title\""),
        "role=web with default livecell.recovery=auto must emit data-livecell-restore; body={}",
        initial.body
    );
    let session_cookie = initial.set_cookie("kxed_livecell_session");
    let mounted = MountedPageTokens::parse(&initial.body);

    // 2. 在 `web-1` 上更新表单字段，模拟用户已填写但未提交的表单草稿。
    let update_req = json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 0,
        "event_id": "edit-1",
        "kind": "event",
        "target": "root",
        "payload": {},
        "updates": [
            {"path": "field:title", "value": "Quarterly Report"},
            {"path": "field:note", "value": "Survive SIGTERM failover"}
        ],
        "calls": []
    });
    let updated = http_request(
        web1.http(),
        "POST",
        "/_livecell",
        Some(&update_req.to_string()),
        session_cookie.as_deref(),
    )
    .await;
    assert_eq!(updated.status, 200, "update on web-1: {}", updated.body);
    let updated_json: Value = serde_json::from_str(&updated.body).expect("update json");
    assert_eq!(updated_json["revision"], 1);

    // 3. SIGTERM 优雅停掉 `web-1`。
    web1.stop_gracefully().await;

    // 4. 浏览器带着 `web-1` 的旧 page 向 `web-2` 发起 WS `connect`，验证返回 `Effect::Remount { reason: "gone" }`。
    let ws_url = format!("ws://{}/_livecell", web2.http());
    let (mut socket, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("ws connect web-2");
    let connect_msg = json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 1,
        "event_id": "reconnect-1",
        "kind": "connect",
        "target": "connect",
        "payload": {},
        "updates": [],
        "calls": []
    });
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            connect_msg.to_string().into(),
        ))
        .await
        .expect("send connect to web-2");
    let frame = tokio::time::timeout(EVENT_LIMIT, socket.next())
        .await
        .expect("ws reply from web-2")
        .expect("ws stream item")
        .expect("ws message ok");
    let signal: Value = serde_json::from_str(frame.to_text().expect("text frame")).unwrap();
    assert_eq!(
        signal["effects"][0]["kind"], "remount",
        "web-2 must reply Effect::Remount instead of page_gone: {signal}"
    );
    assert_eq!(signal["effects"][0]["reason"], "gone", "{signal}");
    let _ = socket.close(None).await;

    // 5. 浏览器按收到的 Remount 信号带着原表单快照向 `web-2` 发起 `kind = "remount"` POST。
    let remount_req = json!({
        "version": 1,
        "connection": mounted.connection,
        "page": mounted.page,
        "csrf": mounted.csrf,
        "revision": 1,
        "event_id": "remount-1",
        "kind": "remount",
        "target": "/form",
        "payload": {},
        "updates": [
            {"path": "field:title", "value": "Quarterly Report"},
            {"path": "field:note", "value": "Survive SIGTERM failover"}
        ],
        "calls": []
    });
    let remounted = http_request(
        web2.http(),
        "POST",
        "/_livecell",
        Some(&remount_req.to_string()),
        session_cookie.as_deref(),
    )
    .await;
    assert_eq!(
        remounted.status, 200,
        "remount on web-2: {}",
        remounted.body
    );
    let remount_json: Value = serde_json::from_str(&remounted.body).expect("remount json");
    let new_page = remount_json["page"]
        .as_str()
        .expect("new page token")
        .to_owned();
    let new_connection = remount_json["connection"]
        .as_str()
        .expect("new connection token")
        .to_owned();
    let new_csrf = remount_json["csrf"]
        .as_str()
        .expect("new csrf token")
        .to_owned();
    assert_ne!(new_page, mounted.page, "remount must mint a fresh page");
    assert_eq!(remount_json["effects"][0]["kind"], "morph");
    assert_eq!(remount_json["effects"][0]["target"], mounted.page);
    let morphed_html = remount_json["effects"][0]["html"]
        .as_str()
        .expect("morphed html");
    assert!(
        morphed_html.contains("Quarterly Report")
            && morphed_html.contains("Survive SIGTERM failover"),
        "remounted HTML must restore form fields in place: {morphed_html}"
    );

    // 6. 在 `web-2` 上用恢复后的新 page 调用 `save`，确认组件状态与 `field_store` 完整可用。
    let new_cookie = remounted
        .set_cookie("kxed_livecell_session")
        .or(session_cookie);
    let save_req = json!({
        "version": 1,
        "connection": new_connection,
        "page": new_page,
        "csrf": new_csrf,
        "revision": remount_json["revision"],
        "event_id": "save-after-remount",
        "kind": "event",
        "target": "root",
        "payload": {},
        "updates": [],
        "calls": [{"method": "save", "params": [], "metadata": {}}]
    });
    let saved = http_request(
        web2.http(),
        "POST",
        "/_livecell",
        Some(&save_req.to_string()),
        new_cookie.as_deref(),
    )
    .await;
    assert_eq!(saved.status, 200, "save on web-2: {}", saved.body);
    let saved_json: Value = serde_json::from_str(&saved.body).expect("save json");
    assert_eq!(saved_json["returns"][0]["title"], "Quarterly Report");
    assert_eq!(saved_json["returns"][0]["note"], "Survive SIGTERM failover");
    assert_eq!(saved_json["returns"][0]["pid"], web2.pid());

    web2.stop_gracefully().await;
}
