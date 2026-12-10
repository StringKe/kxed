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

    fn secret_of(&self, id: u64) -> String {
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
    assert_eq!(resource.secret_of(2), "enc:v1:ghp_secret_token");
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
    assert_eq!(resource.secret_of(1), "enc:v1:original-secret");
    page.assert_see("Engineering");

    // 输入新密钥保存：正确轮换密文。
    let rotate = page
        .set("field:api_secret", "sk_live_rotated")
        .submit(ACTION_SAVE)
        .await
        .expect("save rotated secret");
    assert_eq!(rotate.error, None);
    assert_eq!(resource.secret_of(1), "enc:v1:sk_live_rotated");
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

    page.assert_see("dept load failed");
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct MemberRecord {
    id: u64,
    name: String,
    edit_note: String,
}

#[derive(Clone, Default)]
struct SplitFormMembers {
    created_payloads: Arc<Mutex<Vec<Value>>>,
    updated_payloads: Arc<Mutex<Vec<Value>>>,
    records: Arc<Mutex<Vec<MemberRecord>>>,
}

impl ResourceContract for SplitFormMembers {
    type Record = MemberRecord;
    type Id = u64;

    fn label() -> String {
        "Member".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name").required())
    }

    fn create_form(&self) -> Schema {
        Self::form().component(TextInput::make("invite_code").label("Invite Code").required())
    }

    fn edit_form(&self) -> Schema {
        Self::form().component(TextInput::make("edit_note").label("Edit Note").required())
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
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
        self.created_payloads.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.updated_payloads.lock().unwrap().push(data.clone());
        if let Some(rec) = self.records.lock().unwrap().iter_mut().find(|r| r.id == *id) {
            if let Some(name) = data.get("name").and_then(Value::as_str) {
                rec.name = name.to_owned();
            }
            if let Some(note) = data.get("edit_note").and_then(Value::as_str) {
                rec.edit_note = note.to_owned();
            }
        }
        Ok(())
    }
}

#[tokio::test]
async fn create_and_edit_forms_validate_dehydrate_and_project_instance_fields() {
    let resource = SplitFormMembers {
        created_payloads: Arc::default(),
        updated_payloads: Arc::default(),
        records: Arc::new(Mutex::new(vec![MemberRecord {
            id: 7,
            name: "Alice".to_owned(),
            edit_note: "initial-note".to_owned(),
        }])),
    };
    let runtime = LivecellRuntime::default();
    let r_create = resource.clone();
    runtime
        .page("/members/create", move || CreatePage::make(r_create.clone()))
        .unwrap();
    let r_edit = resource.clone();
    runtime
        .page("/members/{id}/edit", move || EditPage::make(r_edit.clone()))
        .unwrap();

    // 1. 新建页缺少 create_form 新增必填字段 invite_code 时，服务端校验拦截。
    let mut create = runtime
        .test("/members/create", Viewer::anonymous())
        .await
        .expect("mount create");
    create.set("field:name", "Bob").submit(ACTION_SAVE).await.unwrap();
    assert!(resource.created_payloads.lock().unwrap().is_empty());

    // 2. 填写 invite_code 后提交成功，create() 收到该字段而非被静默剥离。
    create
        .set("field:invite_code", "INV-2026")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let created = resource.created_payloads.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["name"], "Bob");
    assert_eq!(created[0]["invite_code"], "INV-2026");

    // 3. 编辑页回显 edit_form 新增字段 edit_note，并校验/提交该字段。
    let mut edit = runtime
        .test("/members/7/edit", Viewer::anonymous())
        .await
        .expect("mount edit");
    edit.assert_see("initial-note");

    edit.set("field:edit_note", "")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert!(resource.updated_payloads.lock().unwrap().is_empty());

    edit.set("field:edit_note", "updated-note")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let updated = resource.updated_payloads.lock().unwrap().clone();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0]["edit_note"], "updated-note");
}

#[test]
fn default_record_label_falls_back_in_documented_order() {
    let en = crate::sdui::Language::default();
    assert_eq!(
        SplitFormMembers::record_label(&json!({"name": "Alice", "title": "T", "id": 1}), &en),
        "Alice"
    );
    assert_eq!(
        SplitFormMembers::record_label(&json!({"name": "  ", "title": "Lead", "id": 1}), &en),
        "Lead"
    );
    assert_eq!(
        SplitFormMembers::record_label(&json!({"label": "Ops", "id": 1}), &en),
        "Ops"
    );
    assert_eq!(
        SplitFormMembers::record_label(&json!({"id": 42}), &en),
        "42"
    );
    assert_eq!(
        SplitFormMembers::record_label(&json!({}), &en),
        "Member"
    );
}

#[test]
fn chinese_headings_omit_redundant_prefix_spacing() {
    use crate::sdui::{Language, Locale};
    let zh = Language::new(Locale::parse("zh-CN").unwrap(), None);
    assert_eq!(
        crate::fly::i18n::text(&zh, "fly-create-heading", &[("resource", "API 令牌".into())]),
        "新建API 令牌"
    );
    assert_eq!(
        crate::fly::i18n::text(&zh, "fly-edit-heading", &[("record", "OKCall".into())]),
        "编辑OKCall"
    );
    assert_eq!(
        crate::fly::i18n::text(&zh, "fly-view-heading", &[("resource", "OKCall".into())]),
        "OKCall 详情"
    );
    assert_eq!(
        crate::fly::i18n::text(&zh, "fly-import-heading", &[("resource", "API 令牌".into())]),
        "导入API 令牌"
    );
}

#[tokio::test]
async fn view_page_header_demotes_extra_primary_actions_and_handles_missing_key_field() {
    use crate::fly::resource::{ActionScope, ResourceAction, ViewPage};

    #[derive(Clone, Default)]
    struct MultiActionResource;

    impl ResourceContract for MultiActionResource {
        type Record = MemberRecord;
        type Id = u64;

        fn label() -> String {
            "Member".to_owned()
        }

        fn form() -> Schema {
            Schema::new().component(TextInput::make("name").label("Name"))
        }

        fn actions() -> Vec<ResourceAction> {
            vec![ResourceAction::new("publish", ActionScope::Record)
                .configure(|a| a.label("Publish").primary())]
        }

        async fn access(
            &self,
            _viewer: &Viewer,
            _id: Option<&Self::Id>,
        ) -> Result<ResourceAccess, ResourceError> {
            Ok(ResourceAccess::all())
        }

        async fn authorize_action(
            &self,
            _viewer: &Viewer,
            _action: &str,
            _id: Option<&Self::Id>,
        ) -> Result<bool, ResourceError> {
            Ok(true)
        }

        async fn find(&self, _viewer: &Viewer, id: &Self::Id) -> Result<Self::Record, ResourceError> {
            Ok(MemberRecord {
                id: *id,
                name: "OKCall".to_owned(),
                edit_note: String::new(),
            })
        }

        async fn list(
            &self,
            _viewer: &Viewer,
            _query: &TableQuery,
        ) -> Result<RecordPage, ResourceError> {
            // 故意缺少默认 key_field ("id")，验证不会 panic 且走完告警分支。
            Ok(RecordPage::new(vec![Record::new(
                "row-1",
                json!({"uid": 1, "name": "MissingKey"}),
            )]))
        }
    }

    let runtime = LivecellRuntime::default();
    runtime
        .page("/multi/{id}", || ViewPage::make(MultiActionResource))
        .unwrap();
    runtime
        .page("/multi", || ListPage::make(MultiActionResource))
        .unwrap();

    let view = runtime
        .test("/multi/7", Viewer::anonymous())
        .await
        .expect("mount view");
    let html = view.html();
    // 页头只保留一个实心 Primary（Edit），自定义 Publish 自动降为默认描边次级按钮。
    assert_eq!(
        html.matches("kxed-color-primary").count(),
        1,
        "only Edit should stay solid primary: {html}"
    );
    assert!(html.contains("Publish"), "{html}");
    assert!(html.contains("kxed-button-outlined"), "{html}");

    let list = runtime
        .test("/multi", Viewer::anonymous())
        .await
        .expect("mount list with missing key_field");
    list.assert_see("MissingKey");
}
