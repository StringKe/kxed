//! 只写必需方法、记录是领域结构体的资源：`record_value` 与 `table` 走默认实现，记录投影只带身份与表单字段，租户与密码哈希这类列不进渲染面。

use crate::resource::{ResourceAccess, ResourceContract, ResourceError};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{MemoryRecords, SharedRecordSource, TableCapabilities, TableState};
use kxed_livecell_sdui::{TextInput, Viewer};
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
