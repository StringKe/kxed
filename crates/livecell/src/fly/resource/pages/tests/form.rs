use crate::fly::resource::{
    CreatePage, EditPage, FormData, ListPage, ResourceAccess, ResourceContract, ResourceError,
    ResourceRoutes, ACTION_SAVE,
};
use crate::sdui::table::{
    FilterOption, Record, RecordPage, SelectFilter, Table, TableQuery, TableState, TextColumn,
};
use crate::sdui::{LivecellRuntime, Schema, SecretInput, Select, SelectOption, TextInput, Viewer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct IntegrationRecord {
    id: u64,
    name: String,
    dept: String,
    region: String,
    secret_ciphertext: String,
}

#[derive(Clone)]
struct Integrations {
    records: Arc<Mutex<Vec<IntegrationRecord>>>,
    fail_options: Arc<Mutex<bool>>,
    barrier: Option<Arc<Barrier>>,
}

impl Integrations {
    fn seed(concurrent_barrier: bool) -> Self {
        Self {
            records: Arc::new(Mutex::new(vec![IntegrationRecord {
                id: 1,
                name: "Stripe".to_string(),
                dept: "eng".to_string(),
                region: "us".to_string(),
                secret_ciphertext: "enc:v1:original-secret".to_string(),
            }])),
            fail_options: Arc::new(Mutex::new(false)),
            barrier: concurrent_barrier.then(|| Arc::new(Barrier::new(2))),
        }
    }

    fn read_secret(&self, id: u64) -> String {
        self.records
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .secret_ciphertext
            .clone()
    }
}

impl ResourceContract for Integrations {
    type Id = u64;
    type Record = IntegrationRecord;

    fn label() -> String {
        "Integration".to_string()
    }

    fn plural_label() -> String {
        "Integrations".to_string()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/integrations")
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("name").label("Name").required())
            .component(Select::make("dept").label("Department"))
            .component(Select::make("region").label("Region"))
            .component(
                SecretInput::make("api_secret")
                    .label("API Secret")
                    .revealable(),
            )
    }

    fn create_form(&self) -> Schema {
        self.dynamic_form()
    }

    fn edit_form(&self) -> Schema {
        self.dynamic_form()
    }

    fn table_for(&self, state: &TableState) -> Table {
        let fail = self.fail_options.clone();
        Table::make(state)
            .column(TextColumn::make("name").label("Name"))
            .filter(
                SelectFilter::make("dept")
                    .label("Department")
                    .options_async(move |_viewer| {
                        let fail = fail.clone();
                        async move {
                            if *fail.lock().unwrap() {
                                return Err(ResourceError::failed("filter options down"));
                            }
                            Ok(vec![
                                FilterOption::new("eng", "Engineering"),
                                FilterOption::new("ops", "Operations"),
                            ])
                        }
                    }),
            )
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("name").label("Name"))
    }

    fn record_value(record: &Self::Record) -> Value {
        json!({
            "id": record.id,
            "name": record.name,
            "dept": record.dept,
            "region": record.region,
            "api_secret": SecretInput::existing_sentinel(),
        })
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let items = self
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|r| Record::new(r.id.to_string(), Self::record_value(r)))
            .collect::<Vec<_>>();
        Ok(RecordPage::new(items))
    }

    async fn find(&self, _viewer: &Viewer, id: &Self::Id) -> Result<Self::Record, ResourceError> {
        self.records
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.id == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("not found"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        // 确保 `$async_options` 绝不会污染提交数据。
        assert!(data.get("$async_options").is_none(), "{data}");
        let form = FormData::new(data);
        let name = form.required_str("name")?;
        let dept = form.required_str("dept")?;
        let region = form.opt_trimmed("region").unwrap_or_default();
        let secret = form
            .opt_secret("api_secret")
            .ok_or_else(|| ResourceError::validation("api_secret", "secret required"))?;
        let mut records = self.records.lock().unwrap();
        let id = records.len() as u64 + 1;
        records.push(IntegrationRecord {
            id,
            name,
            dept,
            region,
            secret_ciphertext: format!("enc:v1:{secret}"),
        });
        Ok(id)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> Result<(), ResourceError> {
        assert!(data.get("$async_options").is_none(), "{data}");
        let form = FormData::new(data);
        let name = form.required_str("name")?;
        let dept = form.required_str("dept")?;
        let new_secret = form.opt_secret("api_secret");
        let mut records = self.records.lock().unwrap();
        let record = records
            .iter_mut()
            .find(|r| r.id == *id)
            .ok_or_else(|| ResourceError::not_found("not found"))?;
        record.name = name;
        record.dept = dept;
        if let Some(secret) = new_secret {
            record.secret_ciphertext = format!("enc:v1:{secret}");
        }
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<(), ResourceError> {
        Ok(())
    }
}

impl Integrations {
    fn dynamic_form(&self) -> Schema {
        let b1 = self.barrier.clone();
        let b2 = self.barrier.clone();
        let fail = self.fail_options.clone();
        Schema::new()
            .component(TextInput::make("name").label("Name").required())
            .component(
                Select::make("dept")
                    .label("Department")
                    .options_async(move |_viewer| {
                        let b = b1.clone();
                        let fail = fail.clone();
                        async move {
                            if let Some(b) = b {
                                b.wait().await;
                            }
                            if *fail.lock().unwrap() {
                                return Err(ResourceError::failed("dept load failed"));
                            }
                            Ok(vec![
                                SelectOption::new("eng", "Engineering"),
                                SelectOption::new("ops", "Operations"),
                            ])
                        }
                    }),
            )
            .component(
                Select::make("region")
                    .label("Region")
                    .options_async(move |_viewer| {
                        let b = b2.clone();
                        async move {
                            if let Some(b) = b {
                                b.wait().await;
                            }
                            Ok(vec![
                                SelectOption::new("us", "United States"),
                                SelectOption::new("eu", "Europe"),
                            ])
                        }
                    }),
            )
            .component(
                SecretInput::make("api_secret")
                    .label("API Secret")
                    .revealable(),
            )
    }
}

fn runtime_for(resource: &Integrations) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let r = resource.clone();
    runtime
        .page("/integrations", move || ListPage::make(r.clone()))
        .unwrap();
    let r = resource.clone();
    runtime
        .page("/integrations/create", move || CreatePage::make(r.clone()))
        .unwrap();
    let r = resource.clone();
    runtime
        .page("/integrations/{id}/edit", move || EditPage::make(r.clone()))
        .unwrap();
    runtime
}

#[tokio::test]
async fn create_page_loads_options_async_concurrently_and_saves_via_form_data() {
    let resource = Integrations::seed(true);
    let runtime = runtime_for(&resource);
    let mut page = runtime
        .test("/integrations/create", Viewer::anonymous())
        .await
        .expect("mount create");

    page.assert_see("Engineering")
        .assert_see("Operations")
        .assert_see("United States")
        .assert_see("Europe");

    let saved = page
        .set("field:name", "  GitHub  ")
        .set("field:dept", "ops")
        .set("field:region", "eu")
        .set("field:api_secret", "ghp_secret_token")
        .submit(ACTION_SAVE)
        .await
        .expect("save create");
    assert_eq!(saved.error, None);
    assert_eq!(resource.read_secret(2), "enc:v1:ghp_secret_token");
}

#[tokio::test]
async fn edit_page_preserves_secret_on_blank_and_rotates_on_new_value() {
    let resource = Integrations::seed(true);
    let runtime = runtime_for(&resource);
    let mut page = runtime
        .test("/integrations/1/edit", Viewer::anonymous())
        .await
        .expect("mount edit");

    // 异步下拉选项已注入且绝不回显密文。
    page.assert_see("Engineering")
        .assert_see("United States")
        .assert_dont_see("enc:v1:original-secret")
        .assert_see("data-kxed-secret-existing=\"true\"");

    // 留空直接保存：保持原密文不变，且异步下拉选项在刷新后仍然保留。
    let keep = page
        .set("field:name", "Stripe Billing")
        .submit(ACTION_SAVE)
        .await
        .expect("save without rotating secret");
    assert_eq!(keep.error, None);
    assert_eq!(resource.read_secret(1), "enc:v1:original-secret");
    page.assert_see("Engineering");

    // 输入新密钥保存：正确轮换密文。
    let rotate = page
        .set("field:api_secret", "sk_live_rotated")
        .submit(ACTION_SAVE)
        .await
        .expect("save rotated secret");
    assert_eq!(rotate.error, None);
    assert_eq!(resource.read_secret(1), "enc:v1:sk_live_rotated");
}

#[tokio::test]
async fn list_page_loads_select_filter_options_async() {
    let resource = Integrations::seed(false);
    let runtime = runtime_for(&resource);
    let page = runtime
        .test("/integrations", Viewer::anonymous())
        .await
        .expect("mount list");

    page.assert_see("Stripe")
        .assert_see("Engineering")
        .assert_see("Operations");
}

#[tokio::test]
async fn options_async_failure_renders_error_state() {
    let resource = Integrations::seed(false);
    *resource.fail_options.lock().unwrap() = true;
    let runtime = runtime_for(&resource);
    let page = runtime
        .test("/integrations/create", Viewer::anonymous())
        .await
        .expect("mount create with failing options");

    page.assert_see("The operation failed");
    page.assert_dont_see("dept load failed");
}
