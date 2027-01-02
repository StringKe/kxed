//! `with_panels` 里注册的带 `ExportAction` 与 `ImportAction` 的 Resource 得到 `{list}/export` 与 `{list}/import`：下载是 BOM 开头的 CSV，导入要 session CSRF，路径里的租户不是登录者的租户时 403。

use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::support::Browser;
use crate::livecell::LivecellPlugin;
use bytes::Bytes;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::RunningPluginHarness;
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::resource::transfer::sheet::MAX_IMPORT_BYTES;
use kxed_livecell::fly::{
    ExportAction, ImportAction, Panel, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError,
};
use kxed_livecell::sdui::{
    MemoryRecords, RecordPage, RecordSource, Schema, TableQuery, TextInput, Viewer, cell_text,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<String>>>);

impl ResourceContract for Notes {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Notes".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(match viewer.tenant() {
            Some("acme") => ResourceAccess::all(),
            _ => ResourceAccess::none(),
        })
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Value> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(id, title)| json!({"id": id + 1, "title": title}))
            .collect();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Note not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut rows = self.0.lock().unwrap();
        rows.push(cell_text(data.get("title")));
        Ok(rows.len() as u64)
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![ExportAction::make(), ImportAction::make()]
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }
}

fn multipart(csrf: &str, csv: &str) -> (String, String) {
    let boundary = "kxed-import-boundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"csrf\"\r\n\r\n{csrf}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"notes.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--{boundary}--\r\n"
    );
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// 请求体按 64 KiB 分帧送出，与真实连接一样先到的 CSRF 字段先被读到。
async fn upload(browser: &Browser, csrf: &str, csv: &str) -> (StatusCode, String) {
    let (content_type, body) = multipart(csrf, csv);
    let frames: Vec<Result<Bytes, std::io::Error>> = body
        .as_bytes()
        .chunks(64 << 10)
        .map(|frame| Ok(Bytes::copy_from_slice(frame)))
        .collect();
    let request = Request::post("/t/acme/notes/import")
        .header(header::CONTENT_TYPE, content_type)
        .header(header::COOKIE, browser.cookie.clone().unwrap_or_default())
        .body(Body::from_stream(futures_util::stream::iter(frames)))
        .unwrap();
    let response = browser.router.clone().call_oneshot(request).await;
    let status = response.status();
    let bytes = kxed_core::http::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// alice 是 acme 的管理员，已登录。
async fn signed_in(notes: &Notes) -> (RunningPluginHarness, Browser) {
    signed_in_on(database(), plugin(), notes).await
}

async fn signed_in_on(
    harness: kxed_core::testing::PluginHarness,
    accounts: crate::livecell::FlyDatabaseAccountPlugin,
    notes: &Notes,
) -> (RunningPluginHarness, Browser) {
    Box::pin(signed_in_on_inner(harness, accounts, notes)).await
}

async fn signed_in_on_inner(
    harness: kxed_core::testing::PluginHarness,
    accounts: crate::livecell::FlyDatabaseAccountPlugin,
    notes: &Notes,
) -> (RunningPluginHarness, Browser) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let resource = notes.clone();
    let accounts = accounts.with_panels(move |ready| {
        Panel::new("admin", "/t/{tenant}", ready.accounts())
            .tenant_parameter("tenant")
            .resource(resource)
            .register(&runtime)?;
        Ok(())
    });
    let running = harness
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(livecell)
        .bundle(accounts)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let accounts = running
        .require_state::<crate::livecell::FlyAccounts>()
        .unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let account = NewAccount {
        username: "alice",
        display_name: "Alice",
        password: PASSWORD,
    };
    let alice = admin.create_user(account).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", PASSWORD)],
        )
        .await;
    (running, browser)
}

#[tokio::test]
async fn export_and_import_routes_follow_the_panel_csrf_and_tenant() {
    let notes = Notes::default();
    let (mut running, mut browser) = signed_in(&notes).await;
    let page = browser.get("/t/acme/notes/import").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let (status, _) = upload(&browser, "forged", "title\nForged").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, html) = upload(&browser, &page.csrf(), "title\nFirst\nSecond").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("2 records imported"), "{html}");
    assert_eq!(*notes.0.lock().unwrap(), ["First", "Second"]);

    let exported = browser.get("/t/acme/notes/export").await;
    assert_eq!(exported.status, StatusCode::OK);
    assert_eq!(exported.html, "\u{feff}Title\nFirst\nSecond\n");
    for path in ["/t/globex/notes/export", "/t/globex/notes/import"] {
        assert_eq!(
            browser.get(path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    running.shutdown().await.unwrap();
}

/// 导入页的基础样式与 Panel 页同样经 Layout 链接：`livecell.assets.local_dir` 覆盖的 `tokens.css` 按覆盖后的 hash 引用，不内联编译期那一份。
#[tokio::test]
async fn the_import_page_links_the_layout_styles_with_local_overrides() {
    let dir = std::env::temp_dir().join(format!("kxed-fly-import-theme-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let theme = ".ops-theme{color:red}";
    std::fs::write(dir.join("tokens.css"), theme).unwrap();
    let notes = Notes::default();
    let harness = database().config_override("livecell.assets.local_dir", dir.to_str().unwrap());
    let (mut running, mut browser) = signed_in_on(harness, plugin(), &notes).await;
    let page = browser.get("/t/acme/notes/import").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let href = format!("{:016x}/tokens.css", kxed_livecell::content_hash(theme));
    assert!(page.html.contains(&href), "{}", page.html);
    assert!(!page.html.contains(theme), "{}", page.html);
    assert!(
        !page.html.contains(kxed_livecell::STYLE_CSS),
        "{}",
        page.html
    );
    let served = browser.get(&format!("/_livecell/assets/{href}")).await;
    assert_eq!(served.html, theme);
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 文件本身在 2 MiB 以内，加上 multipart 分隔与 CSRF 字段后请求体超过缺省的 2 MiB 上限：仍是 Fly 的结果页，不是裸 413。
#[tokio::test]
async fn an_import_over_the_request_body_limit_gets_the_fly_result_page() {
    let notes = Notes::default();
    let (running, browser) = signed_in(&notes).await;
    assert_oversized_import_gets_the_result_page(running, browser, &notes).await;
}

/// SecurityPlugin 的 `security.max_body_bytes` 同样是 2 MiB：它在读请求体时截断，不按长度先回裸 413，Fly 照样给出结果页。
/// 同源校验由 SecurityPlugin 的 CSRF 负责，这里只看请求体上限，关掉它让测试请求不必伪造浏览器头。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
#[tokio::test]
async fn an_oversized_import_gets_the_fly_result_page_behind_the_security_plugin() {
    let notes = Notes::default();
    let harness = database()
        .config_override("security.csrf.enabled", false)
        .plugin(crate::security::SecurityPlugin::new());
    let (running, browser) = signed_in_on(harness, plugin(), &notes).await;
    assert_oversized_import_gets_the_result_page(running, browser, &notes).await;
}

/// `with_export_audit()`：完整发出的下载写一条 `fly_export` 记录，带操作者、租户与查询串；被拒的下载不写。
#[tokio::test]
async fn a_completed_export_writes_one_audit_record() {
    let notes = Notes(Arc::new(Mutex::new(vec!["First".to_owned()])));
    let accounts = plugin().with_export_audit();
    let (mut running, mut browser) = signed_in_on(database(), accounts, &notes).await;
    let exported = browser.get("/t/acme/notes/export?search=Fir").await;
    assert_eq!(exported.status, StatusCode::OK);
    assert_eq!(
        browser.get("/t/globex/notes/export").await.status,
        StatusCode::FORBIDDEN
    );
    let db = running
        .require_state::<crate::seaorm::sea_orm::DatabaseConnection>()
        .unwrap();
    let records = crate::seaorm::audit::records(&*db, "fly_export")
        .await
        .unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].action, "export");
    assert_eq!(
        records[0].changes,
        json!({"resource": "t-acme-notes", "tenant": "acme", "query": "search=Fir"})
    );
    assert!(records[0].actor_id.is_some(), "{records:?}");
    running.shutdown().await.unwrap();
}

async fn assert_oversized_import_gets_the_result_page(
    mut running: RunningPluginHarness,
    mut browser: Browser,
    notes: &Notes,
) {
    let page = browser.get("/t/acme/notes/import").await;
    let header = "title\n";
    let csv = format!(
        "{header}{}",
        "x".repeat(MAX_IMPORT_BYTES - 1 - header.len())
    );
    let (status, html) = upload(&browser, &page.csrf(), &csv).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{html}");
    assert!(html.contains("kxed-fly"), "{html}");
    assert!(
        html.contains("The upload is larger than the server accepts"),
        "{html}"
    );
    assert!(html.contains("href=\"/t/acme/notes/import\""), "{html}");
    assert!(notes.0.lock().unwrap().is_empty());
    running.shutdown().await.unwrap();
}
