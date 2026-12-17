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

#[derive(Clone, Default)]
struct ConditionalMetaResource {
    created: Arc<Mutex<Vec<Value>>>,
}

impl ResourceContract for ConditionalMetaResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Campaign".to_string()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/campaigns")
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("id").label("ID"))
    }

    fn form() -> Schema {
        use crate::sdui::{ClosureCtx, Section};

        fn is_relay(ctx: &ClosureCtx<'_>) -> bool {
            ctx.get("path").and_then(Value::as_str) == Some("private_relay")
        }
        fn is_igaming(ctx: &ClosureCtx<'_>) -> bool {
            let Some(cid) = ctx.get("channel_id").and_then(Value::as_str) else {
                return false;
            };
            ctx.get("$channel_meta")
                .and_then(Value::as_object)
                .and_then(|map| map.get(cid))
                .and_then(|meta| meta.get("kind"))
                .and_then(Value::as_str)
                == Some("igaming")
        }
        fn has_domains(ctx: &ClosureCtx<'_>) -> bool {
            let Some(cid) = ctx.get("channel_id").and_then(Value::as_str) else {
                return false;
            };
            ctx.get("$channel_meta")
                .and_then(Value::as_object)
                .and_then(|map| map.get(cid))
                .and_then(|meta| meta.get("domains"))
                .and_then(Value::as_array)
                .is_some_and(|arr| !arr.is_empty())
        }
        fn show_invite_domain(ctx: &ClosureCtx<'_>) -> bool {
            is_igaming(ctx) && has_domains(ctx)
        }

        Schema::new()
            .component(
                Select::make("path")
                    .label("Path")
                    .live()
                    .options([
                        SelectOption::new("direct", "Direct"),
                        SelectOption::new("private_relay", "Private Relay"),
                    ]),
            )
            .component(
                Section::make("Private")
                    .visible(is_relay)
                    .schema(Schema::new().component(
                        Select::make("private_chat_id")
                            .label("Private Chat")
                            .required()
                            .options_async(|_| async {
                                Ok(vec![SelectOption::new("-1001", "Relay Group")])
                            }),
                    )),
            )
            .component(
                Section::make("Target").schema(
                    Schema::new()
                        .component(
                            Select::make("channel_id")
                                .label("Channel")
                                .live()
                                .options([
                                    SelectOption::new("ch_1", "HA777"),
                                    SelectOption::new("ch_2", "Web Only"),
                                ]),
                        )
                        .component(
                            TextInput::make("inviter_code")
                                .label("Inviter")
                                .required()
                                .visible(is_igaming),
                        )
                        .component(
                            Select::make("invite_domain")
                                .label("Domain")
                                .visible(show_invite_domain)
                                .options([SelectOption::new("www.ha777.me", "www.ha777.me")]),
                        ),
                ),
            )
    }

    fn record_id(record: &Self::Record) -> u64 {
        record["id"].as_u64().unwrap_or(0)
    }

    fn record_value(record: &Self::Record) -> Value {
        record.clone()
    }

    async fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: crate::sdui::MountReason,
        mut form: Value,
    ) -> Result<Value, ResourceError> {
        if let Some(map) = form.as_object_mut() {
            map.entry("path".to_string())
                .or_insert_with(|| json!("direct"));
            map.insert(
                "$channel_meta".to_string(),
                json!({
                    "ch_1": { "kind": "igaming", "domains": ["www.ha777.me"] },
                    "ch_2": { "kind": "web", "domains": [] }
                }),
            );
        }
        Ok(form)
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::<Record>::new()))
    }

    async fn find(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<Self::Record, ResourceError> {
        Err(ResourceError::not_found("missing"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        self.created.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &Self::Id,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn create_page_preserves_conditional_section_and_dollar_metadata_gated_fields_on_save() {
    let resource = ConditionalMetaResource::default();
    let runtime = LivecellRuntime::default();
    let r = resource.clone();
    runtime
        .page("/campaigns", move || ListPage::make(r.clone()))
        .unwrap();
    let r = resource.clone();
    runtime
        .page("/campaigns/create", move || CreatePage::make(r.clone()))
        .unwrap();

    let mut page = runtime
        .test("/campaigns/create", Viewer::anonymous())
        .await
        .expect("mount conditional create");

    // 切到 private_relay 并选中 igaming 渠道后，未填必填 inviter_code 应触发校验失败。
    let rejected = page
        .set("field:path", "private_relay")
        .set("field:private_chat_id", "-1001")
        .set("field:channel_id", "ch_1")
        .submit(ACTION_SAVE)
        .await
        .expect("submit missing inviter_code");
    assert_eq!(rejected.error, None);
    assert!(
        resource.created.lock().unwrap().is_empty(),
        "required field gated by $channel_meta must still validate"
    );

    // 补填 inviter_code 与 invite_domain，即使客户端试图篡改 $channel_meta 也必须以服务端元数据为准。
    let saved = page
        .set("field:$channel_meta", json!({}))
        .set("field:inviter_code", "777765015")
        .set("field:invite_domain", "www.ha777.me")
        .submit(ACTION_SAVE)
        .await
        .expect("save conditional create");
    assert_eq!(saved.error, None);

    let created = resource.created.lock().unwrap();
    assert_eq!(created.len(), 1);
    let submitted = &created[0];
    assert_eq!(submitted["path"], "private_relay");
    assert_eq!(submitted["private_chat_id"], "-1001");
    assert_eq!(submitted["channel_id"], "ch_1");
    assert_eq!(submitted["inviter_code"], "777765015");
    assert_eq!(submitted["invite_domain"], "www.ha777.me");
    assert!(
        submitted.get("$channel_meta").is_none(),
        "server $ metadata must not leak into submitted data: {submitted}"
    );
    assert!(
        submitted.get("$async_options").is_none(),
        "$async_options must not leak into submitted data: {submitted}"
    );
}
