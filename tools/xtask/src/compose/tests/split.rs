use super::super::validate_model;
use super::hardened;
use serde_json::{json, Value};

fn split_member(public: bool) -> Value {
    let mut service = hardened("application:test");
    let environment = service["environment"].as_object_mut().expect("object");
    environment.remove("KXED__TASKS__STORAGE__URL");
    environment.remove("KXED__AUTH__JWT__SECRET");
    environment.remove("KXED__APP__KEY");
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
        "KXED__FABRIC__ALLOW_PROCESS_LOCAL".into(),
        json!("cache,session,rate_limit"),
    );
    service["secrets"] = json!([
        {"source": "fabric_config", "target": "/etc/kxed/environments/production/fabric.toml"},
        {"source": "tasks_config", "target": "/etc/kxed/environments/production/tasks.toml"},
        {"source": "auth_config", "target": "/etc/kxed/environments/production/auth.toml"},
        {"source": "session_config", "target": "/etc/kxed/environments/production/session.toml"},
        {"source": "app_config", "target": "/etc/kxed/environments/production/app.toml"}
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

/// 换配置目录会丢掉 image 基础层，导致同一 image 在各拓扑下的 cookie、容量与超时不一致。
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
    for key in ["KXED__FABRIC__PSK", "KXED__FABRIC__PSK_ACCEPT"] {
        let mut model = split_model();
        model["services"]["public"]["environment"][key] = json!("shared");
        let error = validate_model("split", &model, "application:test").unwrap_err();
        assert!(error.to_string().contains("mounted secret"), "{error}");
        assert!(error.to_string().contains(key), "{error}");
    }
}

#[test]
fn rejects_a_split_mesh_that_leaves_the_process_local_scope_undeclared() {
    let mut model = split_model();
    model["services"]["background"]["environment"]
        .as_object_mut()
        .expect("object")
        .remove("KXED__FABRIC__ALLOW_PROCESS_LOCAL");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("background joins a mesh")
            && error
                .to_string()
                .contains("KXED__FABRIC__ALLOW_PROCESS_LOCAL"),
        "{error}"
    );
}

/// 拼错的名字在进程里启动失败，部署资产层提前拦住并列出合法名字；空串是显式的「一个都不承认」。
#[test]
fn rejects_an_unknown_process_local_surface_and_accepts_an_explicit_empty_list() {
    let mut model = split_model();
    model["services"]["public"]["environment"]["KXED__FABRIC__ALLOW_PROCESS_LOCAL"] =
        json!("cache,sesion");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("\"sesion\"") && error.to_string().contains("task_storage"),
        "{error}"
    );
    model["services"]["public"]["environment"]["KXED__FABRIC__ALLOW_PROCESS_LOCAL"] = json!("");
    validate_model("split", &model, "application:test").unwrap();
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
