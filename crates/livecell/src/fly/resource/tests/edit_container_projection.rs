//! K-009：基础表单与 Edit 专有表单中的 Repeater/Builder 按条目声明逐层过滤敏感旧值与未声明子键，同时保留必要条目身份与用户新输入。

use crate::LivecellRuntime;
use crate::fly::resource::{
    ACTION_SAVE, EditPage, FormScope, ResourceAccess, ResourceContract, ResourceError,
    ResourceRoutes,
};
use crate::sdui::{Builder, BuilderType, Repeater, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn build_schema<const IS_BUILDER: bool, const DEPTH: u8>() -> Schema {
    let leaf = Schema::new()
        .component(TextInput::make("display"))
        .component(TextInput::make("pin").password())
        .component(TextInput::make("token").sensitive());
    let inner = if DEPTH == 2 {
        Schema::new().component(Repeater::make("contacts").schema(leaf))
    } else {
        leaf
    };
    let path = match DEPTH {
        0 => "contacts",
        1 => "profile.contacts",
        _ => "sections",
    };
    let container_schema = Schema::new()
        .component(TextInput::make("profile.name").required())
        .component(TextInput::make("top_pin").password())
        .component(TextInput::make("top_token").sensitive());
    if IS_BUILDER {
        container_schema.component(
            Builder::make(path).types([BuilderType::new("Contact", "Contact").schema(inner)]),
        )
    } else {
        container_schema.component(Repeater::make(path).schema(inner))
    }
}

fn seed_record<const IS_BUILDER: bool, const DEPTH: u8>() -> Value {
    let mut child = json!({
        "id": "10",
        "display": "PLAIN_DISPLAY",
        "pin": "OLD_PIN_SECRET",
        "token": "OLD_TOKEN_SECRET",
        "internal": "UNDECLARED_INTERNAL"
    });
    if DEPTH == 2 {
        child = json!({
            "id": "20",
            "contacts": [child],
            "outer_internal": "OUTER_UNDECLARED"
        });
    }
    if IS_BUILDER {
        child["kind"] = json!("Contact");
    }
    let mut row = json!({
        "id": 1,
        "profile": {"name": "before"},
        "top_pin": "TOP_PIN_SECRET",
        "top_token": "TOP_TOKEN_SECRET"
    });
    match DEPTH {
        0 => row["contacts"] = json!([child]),
        1 => row["profile"]["contacts"] = json!([child]),
        _ => row["sections"] = json!([child]),
    }
    row
}

#[derive(Clone)]
struct ContainerResource<const BASE: bool, const IS_BUILDER: bool, const DEPTH: u8> {
    stored: Arc<Mutex<Value>>,
    seen: Arc<Mutex<Vec<Value>>>,
}

impl<const BASE: bool, const IS_BUILDER: bool, const DEPTH: u8> ResourceContract
    for ContainerResource<BASE, IS_BUILDER, DEPTH>
{
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Container".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/containers")
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn form() -> Schema {
        if BASE {
            build_schema::<IS_BUILDER, DEPTH>()
        } else {
            Schema::new().component(TextInput::make("profile.name").required())
        }
    }

    fn form_for(&self, scope: FormScope) -> Schema {
        match scope {
            FormScope::Edit => build_schema::<IS_BUILDER, DEPTH>(),
            _ => Self::form(),
        }
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(self.stored.lock().unwrap().clone())
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        self.seen.lock().unwrap().push(data.clone());
        Ok(())
    }
}

async fn check_case<const BASE: bool, const IS_BUILDER: bool, const DEPTH: u8>() {
    let seed = seed_record::<IS_BUILDER, DEPTH>();
    let model = ContainerResource::<BASE, IS_BUILDER, DEPTH> {
        stored: Arc::new(Mutex::new(seed.clone())),
        seen: Default::default(),
    };
    let forbidden = [
        "OLD_PIN_SECRET",
        "OLD_TOKEN_SECRET",
        "UNDECLARED_INTERNAL",
        "OUTER_UNDECLARED",
        "TOP_PIN_SECRET",
        "TOP_TOKEN_SECRET",
    ];
    let assert_clean = |stage: &str, text: &str| {
        assert!(
            text.contains("PLAIN_DISPLAY"),
            "base={BASE} builder={IS_BUILDER} depth={DEPTH} {stage} 缺少普通子字段"
        );
        for secret in forbidden {
            assert!(
                !text.contains(secret),
                "base={BASE} builder={IS_BUILDER} depth={DEPTH} {stage} 泄漏了 {secret}"
            );
        }
    };

    let projected = build_schema::<IS_BUILDER, DEPTH>()
        .project(&seed)
        .to_string();
    assert_clean("schema.project", &projected);
    let edit_projected = model.edit_record_value(&seed).to_string();
    assert_clean("edit_record_value", &edit_projected);

    let rt = LivecellRuntime::default();
    let peer = LivecellRuntime::default();
    let key = [7u8; 32];
    for live in [&rt, &peer] {
        live.set_recovery_keys(vec![key]).unwrap();
        live.set_recovery_enabled(true);
        let route_model = model.clone();
        live.page("/containers/{id}/edit", move || {
            EditPage::make(route_model.clone())
        })
        .unwrap();
    }

    let mut page = rt
        .test("/containers/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    assert_clean("initial html", page.html());

    page.set("field:profile.name", "synced");
    let sync = serde_json::to_string(page.sync().await.unwrap()).unwrap();
    assert_clean("sync", &sync);

    page.set("field:profile.name", "");
    let invalid = serde_json::to_string(page.submit(ACTION_SAVE).await.unwrap()).unwrap();
    for secret in forbidden {
        assert!(
            !invalid.contains(secret),
            "base={BASE} builder={IS_BUILDER} depth={DEPTH} invalid 响应泄漏了 {secret}"
        );
    }
    assert!(model.seen.lock().unwrap().is_empty());

    page.set("field:profile.name", "after");
    let pin_bind = match DEPTH {
        0 => "field:contacts.0.pin",
        1 => "field:profile.contacts.0.pin",
        _ => "field:sections.0.contacts.0.pin",
    };
    page.set(pin_bind, "USER_NEW_PIN");
    let saved = serde_json::to_string(page.submit(ACTION_SAVE).await.unwrap()).unwrap();
    assert_clean("save response", &saved);
    assert!(
        !saved.contains("USER_NEW_PIN"),
        "base={BASE} builder={IS_BUILDER} depth={DEPTH} 保存响应回显了新密码"
    );
    assert_clean("reloaded html", page.html());

    let submitted = model.seen.lock().unwrap().clone();
    assert_eq!(submitted.len(), 1);
    let payload = &submitted[0];
    let payload_text = payload.to_string();
    assert_clean("update callback", &payload_text);
    assert!(
        payload_text.contains("USER_NEW_PIN"),
        "base={BASE} builder={IS_BUILDER} depth={DEPTH} 用户新输入的密码未进入提交回调: {payload}"
    );
    if IS_BUILDER {
        assert!(
            payload_text.contains("\"kind\":\"Contact\""),
            "Builder 条目 kind 丢失: {payload}"
        );
    }
    let expected_id = if DEPTH == 2 {
        "\"id\":\"20\""
    } else {
        "\"id\":\"10\""
    };
    assert!(
        payload_text.contains(expected_id),
        "条目 id 丢失: {payload}"
    );

    let remounted = page.remount_on(&peer, "/containers/1/edit").await.unwrap();
    let remount_text = serde_json::to_string(&remounted.response()).unwrap();
    assert_clean("remount", &remount_text);
}

#[tokio::test]
async fn repeater_and_builder_filter_sensitive_and_undeclared_keys_in_base_and_edit_forms() {
    check_case::<true, false, 0>().await;
    check_case::<true, true, 0>().await;
    check_case::<true, false, 1>().await;
    check_case::<true, true, 1>().await;
    check_case::<true, false, 2>().await;
    check_case::<true, true, 2>().await;
    check_case::<false, false, 0>().await;
    check_case::<false, true, 0>().await;
    check_case::<false, false, 1>().await;
    check_case::<false, true, 1>().await;
    check_case::<false, false, 2>().await;
    check_case::<false, true, 2>().await;
}
