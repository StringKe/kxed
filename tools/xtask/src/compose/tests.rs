use super::validate_model;
use serde_json::{json, Value};

fn hardened(image: &str) -> Value {
    json!({
        "image": image,
        "init": true,
        "user": "10001:10001",
        "read_only": true,
        "cap_drop": ["ALL"],
        "security_opt": ["no-new-privileges:true"],
        "ulimits": {"nofile": {"soft": 65536, "hard": 65536}},
        "environment": {
            "KXED_ENV": "production",
            "KXED__SESSION__COOKIE__SECURE": "false",
            "KXED__SERVER__PUBLIC__ENABLED": "true",
            "KXED__TASKS__EXECUTION__ENABLED": "true",
            "KXED__TASKS__SCHEDULING__ENABLED": "true"
        }
    })
}

#[test]
fn accepts_normalized_n1_model() {
    let model = json!({"services": {"app": hardened("application:test")}});
    validate_model("n1", &model, "application:test").unwrap();
}

#[test]
fn rejects_configuration_outside_the_repository_contract() {
    let mut app = hardened("application:test");
    app["environment"]["ROLE"] = json!("all");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("unsupported configuration key"));
}

#[test]
fn rejects_missing_resource_limit() {
    let mut app = hardened("application:test");
    app.as_object_mut().unwrap().remove("ulimits");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("nofile"));
}

#[test]
fn rejects_an_unexpected_service() {
    let model = json!({
        "services": {
            "app": hardened("application:test"),
            "sidecar": hardened("application:test")
        }
    });
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("wrong service set"));
}

fn split_member(public: bool) -> Value {
    let mut service = hardened("application:test");
    let environment = service["environment"].as_object_mut().expect("object");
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
    environment.insert("KXED_CONFIG_DIR".into(), json!("/run/kxed-config"));
    environment.insert(
        "KXED__SERVER__MANAGEMENT__BIND".into(),
        json!("0.0.0.0:9090"),
    );
    environment.insert(
        "KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER".into(),
        json!("true"),
    );
    environment.insert(
        "KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER".into(),
        json!("false"),
    );
    service["secrets"] =
        json!([{"source": "fabric_config", "target": "/run/kxed-config/fabric.toml"}]);
    service["healthcheck"] = json!({
        "test": ["CMD", "curl", "--fail", "--silent", "http://127.0.0.1:9090/readyz"]
    });
    service["ports"] = json!([{"host_ip": "127.0.0.1", "target": 9090, "protocol": "tcp"}]);
    service
}

fn split_model() -> Value {
    json!({"services": {"public": split_member(true), "background": split_member(false)}})
}

#[test]
fn accepts_an_authenticated_split_mesh_with_an_isolated_operations_port() {
    validate_model("split", &split_model(), "application:test").unwrap();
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
fn rejects_probing_readiness_on_the_public_port_once_operations_move() {
    let mut model = split_model();
    model["services"]["public"]["healthcheck"]["test"] = json!([
        "CMD",
        "curl",
        "--fail",
        "--silent",
        "http://127.0.0.1:8080/readyz"
    ]);
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("probe readiness"), "{error}");
}

#[test]
fn rejects_publishing_the_operations_port_beyond_loopback() {
    let mut model = split_model();
    model["services"]["public"]["ports"] =
        json!([{"host_ip": "0.0.0.0", "target": 9090, "protocol": "tcp"}]);
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("loopback"), "{error}");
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

/// N=1 拓扑没有第二个进程，进程内语义不需要声明，不能被这条判据误伤。
#[test]
fn does_not_require_a_process_local_scope_on_a_single_process_topology() {
    let model = json!({"services": {"app": hardened("application:test")}});
    validate_model("n1", &model, "application:test").unwrap();
}
