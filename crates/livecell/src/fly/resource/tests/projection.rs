//! 只写必需方法、记录是领域结构体的资源：`record_value` 与 `table` 走默认实现，记录投影只带身份与表单字段，租户与密码哈希这类列不进渲染面。

use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError};
use crate::sdui::schema::Schema;
use crate::sdui::table::{MemoryRecords, SharedRecordSource, TableCapabilities, TableState};
use crate::sdui::{TextInput, Viewer};
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Serialize, serde::Deserialize)]
struct Account {
    id: u64,
    name: String,
    profile: Profile,
    tenant_id: String,
    password_hash: String,
}

#[derive(Serialize, serde::Deserialize)]
struct Profile {
    city: String,
    phone: String,
}

fn account() -> Account {
    Account {
        id: 7,
        name: "Ada".to_owned(),
        profile: Profile {
            city: "Oslo".to_owned(),
            phone: "555".to_owned(),
        },
        tenant_id: "t-1".to_owned(),
        password_hash: "argon2id$...".to_owned(),
    }
}

struct Accounts;

impl ResourceContract for Accounts {
    type Record = Account;
    type Id = u64;

    fn label() -> String {
        "Account".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("name").label("Name"))
            .component(TextInput::make("profile.city").label("City"))
            .component(TextInput::make("password").sensitive())
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![Self::record_value(&account())]))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Account, ResourceError> {
        Ok(account())
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Err(ResourceError::denied("read only"))
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Err(ResourceError::denied("read only"))
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::denied("read only"))
    }
}

#[test]
fn the_default_record_value_keeps_the_key_and_form_fields_only() {
    assert_eq!(
        Accounts::record_value(&account()),
        json!({"id": 7, "name": "Ada", "profile": {"city": "Oslo"}})
    );
    assert_eq!(Accounts::record_id(&account()), 7);
}

#[tokio::test]
async fn the_default_table_lists_the_form_fields() {
    let mut state = TableState::new("accounts", Accounts.records(&Viewer::anonymous()));
    state.load().await;
    let table = Accounts::table(&state);
    assert_eq!(
        table.capabilities(),
        TableCapabilities::new().columns(["name", "profile.city"])
    );
    let html = table.render().into_string();
    assert!(html.contains(">City<") && html.contains(">Oslo<"), "{html}");
    assert!(
        !html.contains("argon2id") && !html.contains("t-1"),
        "{html}"
    );
}

struct AccountsWithDetail;

impl ResourceContract for AccountsWithDetail {
    type Record = Account;
    type Id = u64;

    fn label() -> String {
        "AccountDetail".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("name").label("Name"))
            .component(TextInput::make("password").sensitive())
    }

    fn infolist(record: &Value) -> crate::sdui::Infolist {
        crate::sdui::Infolist::make(record.clone())
            .entry(crate::sdui::TextEntry::make("name").label("Name"))
            .entry(crate::sdui::TextEntry::make("profile.phone").label("Phone"))
            .entry(crate::sdui::TextEntry::make("owner_name").label("Owner"))
    }

    async fn view_record_value(&self, _viewer: &Viewer, record: &Account) -> Value {
        let mut value = Self::record_value(record);
        if let Value::Object(map) = &mut value {
            map.insert("owner_name".to_owned(), json!("Resolved Owner"));
        }
        value
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Account, ResourceError> {
        Ok(account())
    }
}

#[test]
fn record_value_preserves_infolist_fields_without_leaking_unreferenced_columns() {
    let value = AccountsWithDetail::record_value(&account());
    assert_eq!(
        value,
        json!({
            "id": 7,
            "name": "Ada",
            "profile": { "phone": "555" }
        })
    );
    assert!(value.get("tenant_id").is_none());
    assert!(value.get("password_hash").is_none());
}

#[tokio::test]
async fn view_page_uses_async_view_record_value_hook() {
    use crate::fly::resource::ViewPage;
    use crate::LivecellRuntime;

    let runtime = LivecellRuntime::default();
    runtime
        .page("/accounts/{id}", || ViewPage::make(AccountsWithDetail))
        .unwrap();
    let mounted = runtime
        .mount("/accounts/7", None, Viewer::anonymous())
        .await
        .unwrap();
    let html = mounted.html.__rendered();
    assert!(html.contains("Resolved Owner"), "{html}");
    assert!(html.contains("555"), "{html}");
    assert!(!html.contains("argon2id"), "{html}");
}

struct CapabilityGatedAccounts {
    allow_create: bool,
    allow_delete: bool,
}

impl ResourceContract for CapabilityGatedAccounts {
    type Record = Account;
    type Id = u64;

    fn label() -> String {
        "Gated".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name"))
    }

    fn supports_create(&self) -> bool {
        self.allow_create
    }

    fn supports_delete(&self) -> bool {
        self.allow_delete
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![Self::record_value(&account())]))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Account, ResourceError> {
        Ok(account())
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(8)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

struct ProcedureGatedResource;

impl ResourceContract for ProcedureGatedResource {
    type Record = Account;
    type Id = u64;

    fn label() -> String {
        "ProcGated".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name"))
    }

    fn procedures() -> Option<crate::fly::resource::ResourceProcedures> {
        Some(
            crate::fly::resource::ResourceProcedures::new()
                .list("accounts.list")
                .find("accounts.find")
                .update("accounts.update"),
        )
    }
}

#[test]
fn supports_create_and_delete_follow_procedures_or_default_true() {
    assert!(Accounts.supports_create());
    assert!(Accounts.supports_delete());
    assert!(!ProcedureGatedResource.supports_create());
    assert!(!ProcedureGatedResource.supports_delete());
}

#[tokio::test]
async fn supports_create_and_delete_gate_buttons_and_events_across_pages() {
    use crate::fly::resource::{CreatePage, EditPage, ListPage, ViewPage, ACTION_DELETE};
    use crate::LivecellRuntime;

    let runtime = LivecellRuntime::default();
    runtime
        .page("/gated", || {
            ListPage::make(CapabilityGatedAccounts {
                allow_create: false,
                allow_delete: false,
            })
        })
        .unwrap();
    runtime
        .page("/gated/create", || {
            CreatePage::make(CapabilityGatedAccounts {
                allow_create: false,
                allow_delete: false,
            })
        })
        .unwrap();
    runtime
        .page("/gated/{id}", || {
            ViewPage::make(CapabilityGatedAccounts {
                allow_create: false,
                allow_delete: false,
            })
        })
        .unwrap();
    runtime
        .page("/gated/{id}/edit", || {
            EditPage::make(CapabilityGatedAccounts {
                allow_create: false,
                allow_delete: false,
            })
        })
        .unwrap();

    // 列表页不渲染新建链接与行内删除按钮，且删除事件被拒绝。
    let mut list = runtime.test("/gated", Viewer::anonymous()).await.unwrap();
    let list_html = list.html();
    assert!(!list_html.contains("/gated/create"), "{list_html}");
    assert!(!list_html.contains(ACTION_DELETE), "{list_html}");
    let del_list = list.call(ACTION_DELETE, [json!(7)]).await.unwrap();
    let del_list_effects = serde_json::to_string(&del_list.effects).unwrap();
    assert!(del_list_effects.contains("warning"), "{del_list_effects}");

    // 新建页在 supports_create == false 时拒绝挂载。
    let create = runtime
        .mount("/gated/create", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(create.chrome.status, Some(403));

    // 详情页不渲染删除按钮，且删除事件被拒绝。
    let mut view = runtime.test("/gated/7", Viewer::anonymous()).await.unwrap();
    let view_html = view.html();
    assert!(!view_html.contains(ACTION_DELETE), "{view_html}");
    let del_view = view.call(ACTION_DELETE, []).await.unwrap();
    let del_view_effects = serde_json::to_string(&del_view.effects).unwrap();
    assert!(del_view_effects.contains("warning"), "{del_view_effects}");

    // 编辑页不渲染删除按钮，且删除事件被拒绝。
    let mut edit = runtime
        .test("/gated/7/edit", Viewer::anonymous())
        .await
        .unwrap();
    let edit_html = edit.html();
    assert!(!edit_html.contains(ACTION_DELETE), "{edit_html}");
    let del_edit = edit.call(ACTION_DELETE, []).await.unwrap();
    assert!(
        !serde_json::to_string(&del_edit.effects)
            .unwrap()
            .contains("success"),
        "{:?}",
        del_edit.effects
    );
}
