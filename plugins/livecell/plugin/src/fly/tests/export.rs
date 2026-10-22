//! `with_panels` 里注册的带 `ExportAction` 与 `ImportAction` 的 Resource 得到 `{list}/export` 与 `{list}/import`：
//! 下载是 BOM 开头的 CSV，导入要 session CSRF，路径里的租户不是登录者的租户时 403。

use super::seaorm::{database, plugin, PASSWORD, TOTP_KEY};
use super::support::Browser;
use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_livecell_fly::account::NewAccount;
use kxed_livecell_fly::{
    ExportAction, ImportAction, Panel, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError,
};
use kxed_livecell_sdui::{
    cell_text, MemoryRecords, RecordPage, RecordSource, Schema, TableQuery, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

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

    fn actions() -> Vec<ResourceAction> {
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

async fn upload(browser: &Browser, csrf: &str, csv: &str) -> (StatusCode, String) {
    let (content_type, body) = multipart(csrf, csv);
    let request = Request::post("/t/acme/notes/import")
        .header(header::CONTENT_TYPE, content_type)
        .header(header::COOKIE, browser.cookie.clone().unwrap_or_default())
        .body(Body::from(body))
        .unwrap();
    let response = browser.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn export_and_import_routes_follow_the_panel_csrf_and_tenant() {
    let notes = Notes::default();
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let resource = notes.clone();
    let accounts = plugin().with_panels(move |ready| {
        Panel::new("admin", "/t/{tenant}", ready.accounts())
            .tenant_parameter("tenant")
            .resource(resource)
            .register(&runtime)?;
        Ok(())
    });
    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(livecell)
        .plugin(accounts)
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let accounts = running.require_state::<crate::FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let account = NewAccount {
        username: "alice",
        display_name: "Alice",
        password: PASSWORD,
    };
    let alice = admin.create_user(account).await.unwrap();
    admin.add_member(alice, "acme", "admin").await.unwrap();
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
    assert_eq!(exported.html, "\u{feff}title\nFirst\nSecond\n");
    for path in ["/t/globex/notes/export", "/t/globex/notes/import"] {
        assert_eq!(
            browser.get(path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    running.shutdown().await.unwrap();
}
