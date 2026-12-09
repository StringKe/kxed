use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::seaorm::SeaOrmAccountService;
use kxed_livecell::fly::{
    ExportAction, ImportAction, Panel, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceOperation,
};
use kxed_livecell::sdui::{
    cell_text, MemoryRecords, RecordPage, RecordSource, Rule, Schema, TableQuery, TextInput, Viewer,
};
use kxed_plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_spreadsheet::SpreadsheetPlugin;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

pub const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub const PASSWORD: &str = "fly-spreadsheet-password";

pub fn account_tables() -> kxed_livecell::fly::seaorm::AccountTables {
    kxed_livecell::fly::seaorm::AccountTables::with_prefix("test_xlsx").unwrap()
}

pub struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = kxed_plugins::seaorm::audit::history_migrations();
        migrations.extend(SeaOrmAccountService::migrations(account_tables()));
        migrations
    }
}

#[derive(Clone, Default)]
pub struct Items(pub Arc<Mutex<Vec<(String, bool)>>>);

impl ResourceContract for Items {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Items".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(
            TextInput::make("title")
                .label("Title")
                .rule(Rule::required()),
        )
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        if viewer.tenant() != Some("acme") {
            return Ok(ResourceAccess::none());
        }
        if let Some(id) = id {
            let visible = self
                .0
                .lock()
                .unwrap()
                .get((*id as usize).saturating_sub(1))
                .is_some_and(|(_, allowed)| *allowed);
            if !visible {
                return Ok(ResourceAccess::none().allow(ResourceOperation::List));
            }
        }
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Value> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(idx, (title, _))| json!({"id": idx + 1, "title": title}))
            .collect();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Item not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut rows = self.0.lock().unwrap();
        rows.push((cell_text(data.get("title")), true));
        Ok(rows.len() as u64)
    }

    fn actions() -> Vec<ResourceAction> {
        vec![
            ExportAction::make(),
            ExportAction::with_format("xlsx", "Export Excel"),
            ImportAction::make(),
        ]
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

pub struct Browser {
    pub router: Router,
    pub cookie: Option<String>,
}

pub struct RawReply {
    pub status: StatusCode,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl RawReply {
    pub fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

impl Browser {
    pub async fn get(&mut self, path: &str) -> RawReply {
        let mut builder = Request::get(path);
        if let Some(cookie) = &self.cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        self.send(builder.body(Body::empty()).unwrap()).await
    }

    pub async fn post_form(&mut self, path: &str, pairs: &[(&str, &str)]) -> RawReply {
        let encoded = pairs
            .iter()
            .map(|(k, v)| format!("{}={}", percent_encode_form(k), percent_encode_form(v)))
            .collect::<Vec<_>>()
            .join("&");
        let mut builder =
            Request::post(path).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(cookie) = &self.cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        self.send(builder.body(Body::from(encoded)).unwrap()).await
    }

    pub async fn post_file(
        &mut self,
        path: &str,
        csrf: &str,
        filename: &str,
        content_type: &str,
        file_bytes: &[u8],
    ) -> RawReply {
        let boundary = "kxed-fly-xlsx-boundary";
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"csrf\"\r\n\r\n{csrf}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut builder = Request::post(path).header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        );
        if let Some(cookie) = &self.cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        self.send(builder.body(Body::from(body)).unwrap()).await
    }

    async fn send(&mut self, request: Request<Body>) -> RawReply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if let Some(cookie) = response.headers().get(header::SET_COOKIE) {
            if let Ok(raw) = cookie.to_str() {
                if let Some((pair, _)) = raw.split_once(';') {
                    self.cookie = Some(pair.to_owned());
                }
            }
        }
        let body = axum::body::to_bytes(response.into_body(), 4 << 20)
            .await
            .unwrap()
            .to_vec();
        RawReply {
            status,
            content_type,
            body,
        }
    }
}

fn percent_encode_form(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn extract_hidden_input(html: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\"");
    let pos = html
        .find(&needle)
        .unwrap_or_else(|| panic!("missing {name}: {html}"));
    let tag_start = html[..pos].rfind('<').unwrap();
    let tag_end = pos + html[pos..].find('>').unwrap();
    let tag = &html[tag_start..tag_end];
    let val_pos = tag.find("value=\"").unwrap() + "value=\"".len();
    let end = val_pos + tag[val_pos..].find('"').unwrap();
    tag[val_pos..end]
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

pub async fn boot_signed_in(items: &Items) -> (RunningPluginHarness, Browser) {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let resource = items.clone();
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/admin", account_tables())
        .unwrap()
        .with_export_audit()
        .with_panels(move |ready| {
            Panel::new("admin", "/t/{tenant}", ready.accounts())
                .tenant_parameter("tenant")
                .resource(resource)
                .register(&runtime)?;
            Ok(())
        });
    let running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.xlsx")))
        .plugin(SpreadsheetPlugin::new())
        .plugin(livecell)
        .plugin(accounts)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let alice = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    let csrf = extract_hidden_input(&login.text(), "csrf");
    browser
        .post_form(
            "/account/login",
            &[
                ("csrf", &csrf),
                ("username", "alice"),
                ("password", PASSWORD),
            ],
        )
        .await;
    (running, browser)
}
