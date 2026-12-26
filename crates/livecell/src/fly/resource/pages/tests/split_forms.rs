use crate::fly::resource::{
    ACTION_SAVE, ActionScope, CreatePage, EditPage, ListPage, ResourceAccess, ResourceAction,
    ResourceContract, ResourceError, ViewPage,
};
use crate::sdui::table::{Record, RecordPage, TableQuery};
use crate::sdui::{LivecellRuntime, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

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

    fn form_for(&self, scope: crate::fly::FormScope) -> Schema {
        match scope {
            crate::fly::FormScope::Create => Self::form().component(
                TextInput::make("invite_code")
                    .label("Invite Code")
                    .required(),
            ),
            crate::fly::FormScope::Edit => {
                Self::form().component(TextInput::make("edit_note").label("Edit Note").required())
            }
            _ => Self::form(),
        }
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
        if let Some(rec) = self
            .records
            .lock()
            .unwrap()
            .iter_mut()
            .find(|r| r.id == *id)
        {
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
        .page("/members/create", move || {
            CreatePage::make(r_create.clone())
        })
        .unwrap();
    let r_edit = resource.clone();
    runtime
        .page("/members/{id}/edit", move || EditPage::make(r_edit.clone()))
        .unwrap();

    let mut create = runtime
        .test("/members/create", Viewer::anonymous())
        .await
        .expect("mount create");
    create
        .set("field:name", "Bob")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert!(resource.created_payloads.lock().unwrap().is_empty());

    create
        .set("field:invite_code", "INV-2026")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    let created = resource.created_payloads.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["name"], "Bob");
    assert_eq!(created[0]["invite_code"], "INV-2026");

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
    assert_eq!(SplitFormMembers::record_label(&json!({}), &en), "Member");
}

/// 汉字与以拉丁字母或数字开头的名字之间留一个空格，中文名照旧紧贴。
#[test]
fn chinese_headings_space_only_before_latin_or_digit_names() {
    use crate::sdui::{Language, Locale};
    let zh = Language::new(Locale::parse("zh-CN").unwrap(), None);
    let named = |key: &str, arg: &str, value: &str| {
        crate::fly::i18n::text(&zh, key, &[(arg, value.into())])
    };
    for (key, arg, prefix) in [
        ("fly-create-heading", "resource", "新建"),
        ("fly-edit-heading", "record", "编辑"),
        ("fly-import-heading", "resource", "导入"),
    ] {
        for initial in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
            let value = format!("{initial} 令牌");
            assert_eq!(named(key, arg, &value), format!("{prefix} {value}"));
        }
        for value in ["API 令牌", "OKCall", "2026 年报"] {
            assert_eq!(named(key, arg, value), format!("{prefix} {value}"));
        }
        for value in ["订单", "张三", "（临时）", "令牌 A"] {
            assert_eq!(named(key, arg, value), format!("{prefix}{value}"));
        }
    }
    assert_eq!(
        named("fly-view-heading", "resource", "OKCall"),
        "OKCall 详情"
    );
    let en = Language::new(Locale::parse("en").unwrap(), None);
    let english =
        crate::fly::i18n::text(&en, "fly-create-heading", &[("resource", "Order".into())]);
    assert_eq!(english, "New Order");
}

#[tokio::test]
async fn view_page_header_demotes_extra_primary_actions_and_handles_missing_key_field() {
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

        fn actions(&self) -> Vec<ResourceAction> {
            vec![
                ResourceAction::new("publish", ActionScope::Record)
                    .configure(|a| a.label("Publish").primary()),
            ]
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

        async fn find(
            &self,
            _viewer: &Viewer,
            id: &Self::Id,
        ) -> Result<Self::Record, ResourceError> {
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
    assert_eq!(
        html.matches("kxed-color-primary kxed-button-filled")
            .count(),
        1,
        "only the first primary record action is solid, Edit stays outlined: {html}"
    );
    assert!(html.contains("Publish"), "{html}");
    assert!(html.contains("kxed-button-default"), "{html}");

    let list = runtime
        .test("/multi", Viewer::anonymous())
        .await
        .expect("mount list with missing key_field");
    list.assert_see("MissingKey");
}

#[test]
fn overriding_validator_for_applies_consistently_across_all_form_scopes() {
    use crate::fly::FormScope;
    use crate::sdui::Validator;

    struct CustomValidated;
    impl ResourceContract for CustomValidated {
        type Id = u64;
        type Record = Value;
        fn label() -> String {
            "CustomValidated".into()
        }
        fn form() -> Schema {
            Schema::new().component(TextInput::make("name").required())
        }
        fn validator_for(&self, _scope: FormScope) -> Validator {
            Validator::new()
        }
    }

    let resource = CustomValidated;
    let blank = json!({"name": ""});
    for scope in [
        FormScope::Create,
        FormScope::Edit,
        FormScope::InlineEdit,
        FormScope::Import,
    ] {
        assert!(
            resource.validator_for(scope).run(&blank).is_empty(),
            "{scope:?}"
        );
    }
}
