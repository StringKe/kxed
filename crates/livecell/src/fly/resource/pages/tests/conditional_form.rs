use crate::fly::resource::{
    CreatePage, ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
    ACTION_SAVE,
};
use crate::sdui::table::{Record, RecordPage, Table, TableQuery, TableState, TextColumn};
use crate::sdui::{
    ClosureCtx, LivecellRuntime, MountReason, Schema, Section, Select, SelectOption, TextInput,
    Viewer,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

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
            .component(Select::make("path").label("Path").live().options([
                SelectOption::new("direct", "Direct"),
                SelectOption::new("private_relay", "Private Relay"),
            ]))
            .component(
                Section::make("Private").visible(is_relay).schema(
                    Schema::new().component(
                        Select::make("private_chat_id")
                            .label("Private Chat")
                            .required()
                            .options_async(|_| async {
                                Ok(vec![SelectOption::new("-1001", "Relay Group")])
                            }),
                    ),
                ),
            )
            .component(
                Section::make("Target").schema(
                    Schema::new()
                        .component(Select::make("channel_id").label("Channel").live().options([
                            SelectOption::new("ch_1", "HA777"),
                            SelectOption::new("ch_2", "Web Only"),
                        ]))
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
        _reason: MountReason,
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
    for extra in [
        json!({}),
        json!(null),
        json!(false),
        json!({"ch_1":{"kind":"direct"}}),
        json!(["ignored"]),
    ] {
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
            .set("field:$channel_meta", extra)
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
}
