use super::validate_model;
use serde_json::{json, Value};

pub(super) fn hardened(image: &str) -> Value {
    json!({
        "image": image,
        "init": true,
        "user": "10001:10001",
        "read_only": true,
        "cap_drop": ["ALL"],
        "security_opt": ["no-new-privileges:true"],
        "ulimits": {"nofile": {"soft": 65536, "hard": 65536}},
        "volumes": [{"type": "volume", "source": "tasks", "target": "/var/lib/kxed"}],
        "environment": {
            "KXED_ENV": "production",
            "KXED__SESSION__COOKIE__SECURE": "false",
            "KXED__SERVER__PUBLIC__ENABLED": "true",
            "KXED__TASKS__EXECUTION__ENABLED": "true",
            "KXED__TASKS__STORAGE__URL": "sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc",
            "KXED__TASKS__SCHEDULING__ENABLED": "true",
            "KXED__ACCESS__JWT_KEY_BASE64": "",
            "KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64": ""
        }
    })
}

#[test]
fn rejects_an_application_without_the_access_signing_key() {
    let mut app = hardened("application:test");
    app["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__ACCESS__JWT_KEY_BASE64");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("access.jwt_key_base64"),
        "{error}"
    );

    let mut model = split_model();
    model["services"]["public"]["secrets"]
        .as_array_mut()
        .unwrap()
        .retain(|secret| secret["source"] != "access_config");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("access.jwt_key_base64"),
        "{error}"
    );
}

#[test]
fn rejects_an_application_without_an_injected_cookie_key() {
    let mut app = hardened("application:test");
    app["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("session.cookie.protection.key_base64"),
        "{error}"
    );

    let mut model = split_model();
    model["services"]["background"]["secrets"]
        .as_array_mut()
        .unwrap()
        .retain(|secret| secret["source"] != "session_config");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("session.cookie.protection.key_base64"),
        "{error}"
    );
}

#[test]
fn accepts_normalized_n1_model() {
    let model = json!({"services": {"app": hardened("application:test")}});
    validate_model("n1", &model, "application:test").unwrap();
}

#[test]
fn only_caddy_requires_the_net_bind_service_capability() {
    let mut caddy = hardened(&format!("caddy@sha256:{}", "a".repeat(64)));
    let app = behind_proxy(hardened("application:test"));
    caddy["cap_add"] = json!(["NET_BIND_SERVICE"]);
    let mut model = json!({"services": {"app": app, "caddy": caddy}});
    validate_model("caddy", &model, "application:test").unwrap();
    for additions in [
        json!([]),
        json!(["SYS_ADMIN"]),
        json!(["NET_BIND_SERVICE", "SYS_ADMIN"]),
        json!("NET_BIND_SERVICE"),
    ] {
        model["services"]["caddy"]["cap_add"] = additions;
        let error = validate_model("caddy", &model, "application:test").unwrap_err();
        assert!(error.to_string().contains("cap_add"), "{error}");
    }
    model["services"]["caddy"]
        .as_object_mut()
        .unwrap()
        .remove("cap_add");
    let error = validate_model("caddy", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("cap_add"), "{error}");
}

fn behind_proxy(mut app: Value) -> Value {
    app["environment"]["KXED__SECURITY__TRUSTED_PROXY__POLICY"] = json!("forwarded_headers");
    app
}

#[test]
fn trusts_forwarded_headers_only_behind_an_overwriting_proxy() {
    let nginx = hardened(&format!("nginx@sha256:{}", "a".repeat(64)));
    let mut model = json!({"services": {"app": hardened("application:test"), "nginx": nginx}});
    let error = validate_model("nginx", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("TRUSTED_PROXY"), "{error}");
    model["services"]["app"] = behind_proxy(hardened("application:test"));
    validate_model("nginx", &model, "application:test").unwrap();

    let model = json!({"services": {"app": behind_proxy(hardened("application:test"))}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("TRUSTED_PROXY"), "{error}");
}

#[test]
fn application_cannot_add_capabilities_after_dropping_all() {
    let mut model = json!({"services": {"app": hardened("application:test")}});
    model["services"]["app"]["cap_add"] = json!([]);
    validate_model("n1", &model, "application:test").unwrap();
    for additions in [json!(["NET_BIND_SERVICE"]), json!(["ALL"]), json!(null)] {
        model["services"]["app"]["cap_add"] = additions;
        let error = validate_model("n1", &model, "application:test").unwrap_err();
        assert!(error.to_string().contains("cap_add"), "{error}");
    }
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
    service["secrets"] = json!([
        {"source": "fabric_config", "target": "/etc/kxed/environments/production/fabric.toml"},
        {"source": "tasks_config", "target": "/etc/kxed/environments/production/tasks.toml"},
        {"source": "access_config", "target": "/etc/kxed/environments/production/access.toml"},
        {"source": "session_config", "target": "/etc/kxed/environments/production/session.toml"}
    ]);
    service["depends_on"] = json!({"postgres": {"condition": "service_healthy"}});
    service["healthcheck"] = json!({
        "test": ["CMD", "curl", "--fail", "--silent", "http://127.0.0.1:9090/readyz"]
    });
    service["ports"] = json!([{"host_ip": "127.0.0.1", "target": 9090, "protocol": "tcp"}]);
    service
}

fn split_model() -> Value {
    let mut postgres = hardened(
        "postgres:17@sha256:ef257d85f76e48da1c64832459b59fcaba1a4dac97bf5d7450c77753542eee94",
    );
    postgres["volumes"] =
        json!([{"type": "volume", "source": "postgres", "target": "/var/lib/postgresql/data"}]);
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
