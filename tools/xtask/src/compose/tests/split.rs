use super::super::validate_model;
use super::hardened;
use serde_json::{json, Value};

fn split_member(public: bool) -> Value {
    let mut service = hardened("application:test");
    let environment = service["environment"].as_object_mut().expect("object");
    environment.remove("KXED__TASKS__STORAGE__URL");
    environment.remove("KXED__ACCESS__JWT_KEY_BASE64");
    environment.remove("KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64");
    environment.insert(
        "KXED__SERVER__PUBLIC__ENABLED".into(),
        json!(public.to_string()),
    );
    environment.insert(
        "KXED__TASKS__EXECUTION__ENABLED".into(),
        json!((!public).to_string()),
    );
    environment.insert(
        "KXED__TASKS__SCHEDULING__ENABLED".into(),
        json!((!public).to_string()),
    );
    environment.insert(
        "KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER".into(),
        json!("true"),
    );
    environment.insert(
        "KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER".into(),
        json!("false"),
    );
    service["secrets"] = json!([
        {"source": "fabric_config", "target": "/etc/kxed/environments/production/fabric.toml"},
        {"source": "tasks_config", "target": "/etc/kxed/environments/production/tasks.toml"},
        {"source": "access_config", "target": "/etc/kxed/environments/production/access.toml"},
        {"source": "session_config", "target": "/etc/kxed/environments/production/session.toml"}
    ]);
    service["depends_on"] = json!({"postgres": {"condition": "service_healthy"}});
    service
}

pub(super) fn split_model() -> Value {
    let mut postgres = hardened(
        "postgres:18@sha256:77f585114c32fbca283dc835b0596f4e52b51b4c6662d7810b2f4084f60a1873",
    );
    postgres["volumes"] =
        json!([{"type": "volume", "source": "postgres", "target": "/var/lib/postgresql"}]);
    json!({"services": {
        "public": split_member(true),
        "background": split_member(false),
        "postgres": postgres
    }})
}

#[test]
fn accepts_an_authenticated_split_mesh_with_an_isolated_operations_port() {
    validate_model("split", &split_model(), "application:test").unwrap();
}

/// 换配置目录会丢掉 image 基础层，同一 image 在各拓扑下的 cookie、容量与超时就不再一致。
#[test]
fn rejects_a_secret_directory_that_replaces_the_image_config() {
    let mut model = split_model();
    model["services"]["public"]["environment"]["KXED_CONFIG_DIR"] = json!("/run/kxed-config");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("image config base layer"),
        "{error}"
    );
}

#[test]
fn rejects_a_split_mesh_without_a_mounted_fabric_secret() {
    let mut model = split_model();
    model["services"]["background"]
        .as_object_mut()
        .expect("object")
        .remove("secrets");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("shared Fabric PSK"), "{error}");
}

#[test]
fn rejects_a_literal_psk_in_the_process_environment() {
    let mut model = split_model();
    model["services"]["public"]["environment"]["KXED__FABRIC__PSK"] = json!("shared");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("mounted secret"), "{error}");
}

#[test]
fn rejects_a_split_mesh_that_leaves_the_process_local_session_scope_undeclared() {
    let mut model = split_model();
    model["services"]["background"]["environment"]
        .as_object_mut()
        .expect("object")
        .remove("KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER"),
        "{error}"
    );
}

/// 空串或任意字符串不是一个决定；判据必须只接受 true 与 false。
#[test]
fn rejects_a_process_local_scope_that_is_not_a_boolean_decision() {
    let mut model = split_model();
    model["services"]["public"]["environment"]["KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER"] =
        json!("");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("true or false"), "{error}");
}

#[test]
fn rejects_task_storage_lost_with_a_container() {
    let mut app = hardened("application:test");
    app["volumes"] = json!([]);
    let error =
        validate_model("n1", &json!({"services": {"app": app}}), "application:test").unwrap_err();
    assert!(error.to_string().contains("persist"));
    let mut model = split_model();
    model["services"]["postgres"]["volumes"] = json!([]);
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("persist"));
}

#[test]
fn rejects_overriding_shared_task_storage_with_process_local_data() {
    let mut model = split_model();
    model["services"]["public"]["environment"]["KXED__TASKS__STORAGE__URL"] =
        json!("sqlite::memory:");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("shared Task storage"));
}
