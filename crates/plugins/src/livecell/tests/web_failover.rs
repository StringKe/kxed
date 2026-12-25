//! 无 Fabric 集群双 `web` 节点故障切换回归测试：验证 `livecell.recovery = "auto"` 在 `role = web` 下自动激活、共享 `app.key` 跨节点验签 `recovery_proof`、WS/SSE/POST/Upload 全部返回 `Remount` 并原地恢复表单，以及显式 `recovery = false` 保持 `page_gone`。

use crate::livecell::LivecellPlugin;
use crate::livecell::mesh::scripted::browser_socket;
use crate::livecell::socket::{self, ForwardSlot};
use crate::livecell::sse::{HEADER_CONNECTION, HEADER_CSRF, HEADER_PAGE, HEADER_REVISION};
use crate::livecell::warn_count::WarnCount;
use futures_util::StreamExt;
use http_body_util::BodyDataStream;
use kxed_core::ProcessRole;
use kxed_core::crypto::AppKey;
use kxed_core::http::ws::WsMessage as Message;
use kxed_core::http::{Body, Request, Router, StatusCode, header, to_bytes};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::{ACTION_FORM_SAVE, FlyForm, FlyFormRender, ResourceError};
use kxed_livecell::sdui::Schema;
use kxed_livecell::sdui::fields::TextInput;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx,
    RenderSsr, UploadHandler, UploadedFile,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Clone)]
struct SharedRecord {
    state: Arc<Mutex<Value>>,
    saves: Arc<AtomicUsize>,
    mounts: Arc<AtomicUsize>,
}

impl SharedRecord {
    fn new(title: &str, version: i64) -> Self {
        Self {
            state: Arc::new(Mutex::new(json!({ "title": title, "version": version }))),
            saves: Arc::new(AtomicUsize::new(0)),
            mounts: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn current(&self) -> Value {
        self.state.lock().unwrap().clone()
    }
}

struct FormPage {
    record: SharedRecord,
    form: FlyForm,
}

impl FormPage {
    fn schema() -> Schema {
        Schema::new().component(TextInput::make("title").required())
    }
}

impl LiveComponent for FormPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.record.mounts.fetch_add(1, Ordering::AcqRel);
        let initial = self.record.current();
        self.form
            .load(ctx, &Self::schema(), initial)
            .await
            .map_err(kxed_livecell::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.handle_event(&event, ctx).is_some() || !self.form.is_submit_event(&event) {
            return Ok(());
        }
        let (record, reload) = (self.record.clone(), self.record.clone());
        let _ = self
            .form
            .save_and_reload(
                &Self::schema(),
                ctx,
                |data| async move {
                    record.saves.fetch_add(1, Ordering::AcqRel);
                    let mut cur = record.state.lock().unwrap();
                    if data["version"] != cur["version"] {
                        return Err(ResourceError::version_conflict());
                    }
                    let next = cur["version"].as_i64().unwrap_or(0) + 1;
                    *cur = json!({ "title": data["title"], "version": next });
                    Ok(())
                },
                || async move { Ok(reload.current()) },
            )
            .await;
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.form.render(ctx, Self::schema(), FlyFormRender::new())
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

struct WebNode {
    running: RunningPluginHarness,
    router: Router,
    runtime: Arc<LivecellRuntime>,
    slot: Arc<ForwardSlot>,
}

impl WebNode {
    async fn boot(
        record: SharedRecord,
        role: ProcessRole,
        key: Option<&str>,
        recovery: Option<Value>,
    ) -> Self {
        let livecell = LivecellPlugin::new();
        let runtime = livecell.runtime();
        runtime
            .page("/settings", move || FormPage {
                record: record.clone(),
                form: FlyForm::new().version_field("version"),
            })
            .unwrap();
        runtime.set_upload_handler(UploadHandler::new(|req| async move {
            Ok(UploadedFile {
                token: format!("stored/{}", req.name),
                name: req.name,
                content_type: req.content_type,
                size: req.bytes.len() as u64,
            })
        }));
        let mut harness = PluginHarness::new()
            .state(role)
            .config_override("app.url", "http://localhost")
            .plugin(livecell);
        if let Some(key) = key {
            harness = harness.config_override("app.key", key);
        }
        if let Some(mode) = recovery {
            harness = harness.config_override("livecell.recovery", mode);
        }
        let running = harness.boot_http(Router::new(), None).await.unwrap();
        Self {
            router: running.http().unwrap(),
            runtime: running.state::<LivecellRuntime>().unwrap(),
            slot: running.state::<ForwardSlot>().unwrap(),
            running,
        }
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Option<String>, String) {
        let resp = self.router.clone().call_oneshot(request).await;
        let status = resp.status();
        let cookie = resp
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find_map(|v| {
                let pair = v.to_str().ok()?.split(';').next()?;
                pair.starts_with("kxed_livecell_session=")
                    .then(|| pair.to_owned())
            });
        let bytes = kxed_core::http::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        (status, cookie, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn post_cmd(&self, cookie: &str, body: Value) -> (StatusCode, Option<String>, Value) {
        let req = Request::post("/_livecell")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie)
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, new_cookie, text) = self.send(req).await;
        let json = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, new_cookie, json)
    }

    async fn read_sse_frame(&self, page: &MountedAttrs) -> Value {
        let req = Request::get("/_livecell/stream")
            .header(HEADER_PAGE, &page.page)
            .header(HEADER_CONNECTION, &page.connection)
            .header(HEADER_CSRF, &page.csrf)
            .header(HEADER_REVISION, "0")
            .body(Body::empty())
            .unwrap();
        let resp = self.router.call_oneshot(req).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let mut stream = BodyDataStream::new(resp.into_body());
        let mut collected = String::new();
        let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
        while !collected.contains("\n\n") {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let chunk = tokio::time::timeout(left, stream.next())
                .await
                .expect("sse frame timeout")
                .expect("sse stream yielded a frame")
                .expect("sse chunk ok");
            collected.push_str(&String::from_utf8_lossy(&chunk));
        }
        let line = collected
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap_or_else(|| panic!("expected data frame in {collected}"));
        serde_json::from_str(line).expect("valid sse server message")
    }

    async fn ws_connect_frame(&self, page: &MountedAttrs) -> Value {
        let (_open, stop) = watch::channel(false);
        let (ws, browser, inbound) = browser_socket(stop);
        let task = tokio::spawn(socket::websocket(
            ws,
            self.runtime.clone(),
            self.slot.clone(),
        ));
        let connect = page.cmd(
            "ws-connect-1",
            "connect",
            "connect",
            json!({}),
            json!([]),
            json!([]),
        );
        inbound
            .send(Message::Text(connect.to_string().into()))
            .unwrap();
        let frame = tokio::time::timeout(EVENT_LIMIT, browser.frame(0))
            .await
            .expect("ws connect reply");
        task.abort();
        frame
    }
}

struct MountedAttrs {
    page: String,
    connection: String,
    csrf: String,
    proof: Option<String>,
    cookie: String,
}

impl MountedAttrs {
    fn cmd(
        &self,
        id: &str,
        kind: &str,
        target: &str,
        payload: Value,
        updates: Value,
        calls: Value,
    ) -> Value {
        json!({
            "version": 1, "connection": self.connection, "page": self.page, "csrf": self.csrf,
            "revision": 0, "event_id": id, "kind": kind, "target": target,
            "payload": payload, "updates": updates, "calls": calls,
        })
    }

    fn upload(&self) -> Request<Body> {
        Request::post("/_livecell/upload")
            .header(header::COOKIE, &self.cookie)
            .header("x-kxed-page", &self.page)
            .header("x-kxed-connection", &self.connection)
            .header("x-kxed-csrf", &self.csrf)
            .header("x-kxed-revision", "0")
            .header("x-kxed-upload-field", "field%3Aavatar")
            .header("x-kxed-upload-name", "a.txt")
            .header(header::CONTENT_LENGTH, "3")
            .body(Body::from("abc"))
            .unwrap()
    }
}

fn attr(html: &str, name: &str) -> Option<String> {
    let rest = html.split_once(&format!("{name}=\""))?.1;
    Some(rest.split_once('"')?.0.to_owned())
}

async fn mount_settings(node: &WebNode) -> MountedAttrs {
    let (status, cookie, html) = node
        .send(Request::get("/settings").body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    MountedAttrs {
        page: attr(&html, "data-livecell-page").expect("page attr"),
        connection: attr(&html, "data-livecell-connection").expect("connection attr"),
        csrf: attr(&html, "data-livecell-csrf").expect("csrf attr"),
        proof: attr(&html, "data-livecell-recovery-proof"),
        cookie: cookie.expect("session cookie"),
    }
}

#[tokio::test]
async fn web_role_auto_enables_recovery_and_remounts_form_with_proof_across_nodes() {
    let key = AppKey::generate_base64().unwrap();
    let record = SharedRecord::new("Origin Title", 1);
    let mut web1 = WebNode::boot(record.clone(), ProcessRole::Web, Some(key.as_str()), None).await;
    let mut web2 = WebNode::boot(record.clone(), ProcessRole::Web, Some(key.as_str()), None).await;

    // 无 Fabric 集群下，role = web 自动启用 recovery，且 forward 仍保持未激活。
    assert!(web1.runtime.is_recovery_enabled() && web2.runtime.is_recovery_enabled());
    assert!(web1.slot.get().is_none() && web2.slot.get().is_none());

    let mounted = mount_settings(&web1).await;
    let proof = mounted
        .proof
        .clone()
        .expect("FlyForm with version_field emits recovery_proof");
    assert!(!proof.is_empty());

    web1.running.shutdown().await.unwrap();
    record.mounts.store(0, Ordering::Release);

    let gone = json!([{"kind": "remount", "reason": "gone"}]);
    let draft = json!([{"path": "field:title", "value": "Draft from web-1"}]);

    // 1. HTTP POST event 发往 web-2 -> 200 + Effect::Remount { reason: gone }。
    let event = mounted.cmd(
        "evt-1",
        "event",
        "$batch",
        json!({}),
        draft.clone(),
        json!([]),
    );
    let (status, _, reply) = web2.post_cmd(&mounted.cookie, event).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["page"], mounted.page);
    assert_eq!(reply["event_id"], "evt-1");
    assert_eq!(reply["effects"], gone);

    // 2. SSE connect 与 WS connect 发往 web-2 -> Effect::Remount { reason: gone }。
    let sse_frame = web2.read_sse_frame(&mounted).await;
    assert_eq!(
        (&sse_frame["page"], &sse_frame["effects"]),
        (&json!(mounted.page), &gone)
    );
    let ws_frame = web2.ws_connect_frame(&mounted).await;
    assert_eq!(ws_frame["event_id"], "ws-connect-1");
    assert_eq!(
        (&ws_frame["page"], &ws_frame["effects"]),
        (&json!(mounted.page), &gone)
    );

    // 3. Upload POST 发往 web-2 -> 200 + Effect::Remount { reason: gone }。
    let (up_status, _, up_body) = web2.send(mounted.upload()).await;
    assert_eq!(up_status, StatusCode::OK, "{up_body}");
    assert_eq!(
        serde_json::from_str::<Value>(&up_body).unwrap()["effects"],
        gone
    );

    // 4. Remount POST 携带旧表单字段与 recovery_proof 发往 web-2 -> 原地重建新 page 并刷新 session cookie。
    let remount = mounted.cmd(
        "remount-1",
        "remount",
        "/settings",
        json!({"recovery_proof": proof}),
        draft,
        json!([]),
    );
    let (rm_status, new_cookie, rm_json) = web2.post_cmd(&mounted.cookie, remount).await;
    assert_eq!(rm_status, StatusCode::OK, "{rm_json}");
    let new_cookie = new_cookie.expect("web-2 issues fresh session cookie");
    assert_ne!(new_cookie, mounted.cookie);
    assert_eq!(
        record.mounts.load(Ordering::Acquire),
        1,
        "unknown foreign session avoids double mount"
    );
    let remounted = MountedAttrs {
        page: rm_json["page"].as_str().expect("new page").to_owned(),
        connection: rm_json["connection"]
            .as_str()
            .expect("new connection")
            .to_owned(),
        csrf: rm_json["csrf"].as_str().expect("new csrf").to_owned(),
        proof: None,
        cookie: new_cookie,
    };
    assert_ne!(remounted.page, mounted.page);
    assert_eq!(rm_json["effects"][0]["kind"], "morph", "{rm_json}");
    assert_eq!(rm_json["effects"][0]["target"], mounted.page);
    let html = rm_json["effects"][0]["html"].as_str().unwrap();
    assert!(html.contains("Draft from web-1"), "{html}");
    assert!(attr(html, "data-livecell-recovery-proof").is_some());

    // 5. 在重挂后的新 page 上提交保存：共享 app.key 验过 recovery_proof，乐观锁允许落库。
    let save = remounted.cmd(
        "save-1",
        "event",
        "$batch",
        json!({}),
        json!([]),
        json!([{"method": ACTION_FORM_SAVE, "params": []}]),
    );
    let (save_status, _, save_json) = web2.post_cmd(&remounted.cookie, save).await;
    assert_eq!(save_status, StatusCode::OK, "{save_json}");
    assert!(save_json["error"].is_null(), "{save_json}");
    assert_eq!(record.saves.load(Ordering::Acquire), 1);
    assert_eq!(
        record.current(),
        json!({"title": "Draft from web-1", "version": 2})
    );

    web2.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_recovery_false_in_web_role_returns_page_gone() {
    let key = AppKey::generate_base64().unwrap();
    let record = SharedRecord::new("Locked", 1);
    let mut web1 = WebNode::boot(
        record.clone(),
        ProcessRole::Web,
        Some(key.as_str()),
        Some(json!(false)),
    )
    .await;
    let mut web2 = WebNode::boot(
        record,
        ProcessRole::Web,
        Some(key.as_str()),
        Some(json!(false)),
    )
    .await;

    assert!(!web1.runtime.is_recovery_enabled() && !web2.runtime.is_recovery_enabled());

    let mounted = mount_settings(&web1).await;
    web1.running.shutdown().await.unwrap();

    let event = mounted.cmd(
        "evt-gone",
        "event",
        "$batch",
        json!({}),
        json!([]),
        json!([{"method": ACTION_FORM_SAVE, "params": []}]),
    );
    let (status, _, reply) = web2.post_cmd(&mounted.cookie, event).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{reply}");
    assert_eq!(reply["error"], "page_gone");

    let (up_status, _, up_body) = web2.send(mounted.upload()).await;
    assert_eq!(up_status, StatusCode::NOT_FOUND, "{up_body}");
    assert_eq!(
        serde_json::from_str::<Value>(&up_body).unwrap()["error"],
        "page_gone"
    );

    assert_eq!(
        web2.read_sse_frame(&mounted).await["error"]["code"],
        "page_gone"
    );
    assert_eq!(
        web2.ws_connect_frame(&mounted).await["error"]["code"],
        "page_gone"
    );

    let remount = mounted.cmd(
        "rm-denied",
        "remount",
        "/settings",
        json!({}),
        json!([]),
        json!([]),
    );
    let (rm_status, _, rm_json) = web2.post_cmd(&mounted.cookie, remount).await;
    assert!(rm_status.is_client_error(), "{rm_status}: {rm_json}");

    web2.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn web_role_without_app_key_warns_and_single_process_auto_stays_off() {
    let record = SharedRecord::new("WarnCheck", 1);
    let (warnings, guard) = WarnCount::install();
    let mut web_no_key = WebNode::boot(record.clone(), ProcessRole::Web, None, None).await;
    drop(guard);

    assert!(web_no_key.runtime.is_recovery_enabled());
    let logged = warnings.joined();
    assert!(
        logged.contains("app.key"),
        "missing app.key in web role must log a warning: {logged}"
    );
    web_no_key.running.shutdown().await.unwrap();

    // 单进程 all 角色且无 Fabric 集群时，auto 仍保持关闭。
    let mut single = WebNode::boot(record, ProcessRole::All, None, None).await;
    assert!(!single.runtime.is_recovery_enabled());
    single.running.shutdown().await.unwrap();
}
