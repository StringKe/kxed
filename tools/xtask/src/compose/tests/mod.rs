mod split;

use super::{validate_model, validate_uninterpolated_keys};
use serde_json::{json, Value};
use split::split_model;

pub(in crate::compose) fn hardened(image: &str) -> Value {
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
            "KXED__SERVER__MANAGEMENT__BIND": "0.0.0.0:9090",
            "KXED__TASKS__EXECUTION__ENABLED": "true",
            "KXED__TASKS__STORAGE__URL": "sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc",
            "KXED__TASKS__SCHEDULING__ENABLED": "true",
            "KXED__AUTH__JWT__SECRET": "",
            "KXED__APP__KEY": "",
            "KXED__SECURITY__TRUSTED_PROXY__POLICY": "peer"
        },
        "healthcheck": {
            "test": ["CMD", "curl", "--fail", "--silent", "http://127.0.0.1:9090/readyz"]
        },
        "ports": [{"host_ip": "127.0.0.1", "target": 9090, "protocol": "tcp"}]
    })
}

#[test]
fn rejects_an_application_without_the_jwt_signing_key() {
    let mut app = hardened("application:test");
    app["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__AUTH__JWT__SECRET");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("auth.jwt.secret"), "{error}");

    let mut model = split_model();
    model["services"]["public"]["secrets"]
        .as_array_mut()
        .unwrap()
        .retain(|secret| secret["source"] != "auth_config");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("auth.jwt.secret"), "{error}");
}

#[test]
fn rejects_an_application_without_an_injected_app_key() {
    let mut app = hardened("application:test");
    app["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__APP__KEY");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("app.key"), "{error}");

    let mut model = split_model();
    model["services"]["background"]["secrets"]
        .as_array_mut()
        .unwrap()
        .retain(|secret| secret["source"] != "app_config");
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("app.key"), "{error}");
}

/// N=1 拓扑没有第二个进程，进程内语义不需要声明，不能被这条判据误伤。
#[test]
fn accepts_normalized_n1_model() {
    let model = json!({"services": {"app": hardened("application:test")}});
    validate_model("n1", &model, "application:test").unwrap();
}

/// 0.0.0.0 上的 HTTP 绑定缺 management 端口时进程拒绝启动，单进程拓扑同样适用。
#[test]
fn rejects_an_application_without_the_operations_port() {
    let mut app = hardened("application:test");
    app["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__SERVER__MANAGEMENT__BIND");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("operations port"), "{error}");
}

#[test]
fn rejects_probing_readiness_on_the_public_port() {
    let public =
        json!({"test": ["CMD", "curl", "--fail", "--silent", "http://127.0.0.1:8080/readyz"]});
    let mut model = json!({"services": {"app": hardened("application:test")}});
    model["services"]["app"]["healthcheck"] = public.clone();
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("probe readiness"), "{error}");
    let mut model = split_model();
    model["services"]["public"]["healthcheck"] = public;
    let error = validate_model("split", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("probe readiness"), "{error}");
}

#[test]
fn rejects_publishing_the_operations_port_beyond_loopback() {
    let mut model = json!({"services": {"app": hardened("application:test")}});
    model["services"]["app"]["ports"] =
        json!([{"host_ip": "0.0.0.0", "target": 9090, "protocol": "tcp"}]);
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("loopback"), "{error}");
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
    app["environment"]["KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES"] = json!("172.31.1.0/24");
    app
}

/// 代理后的全部连接都来自代理地址：不豁免代理网段会让全体客户端共用一份来源配额，
/// 把来源上限放大到总上限又让单个客户端能占满全部名额。
#[test]
fn proxy_topologies_exempt_the_proxy_network_instead_of_raising_the_source_quota() {
    let exempt = "KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES";
    let model = |change: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let mut app = behind_proxy(hardened("application:test"));
        change(app["environment"].as_object_mut().unwrap());
        let nginx = hardened(&format!("nginx@sha256:{}", "a".repeat(64)));
        json!({"services": {"app": app, "nginx": nginx}})
    };
    validate_model("nginx", &model(&|_| {}), "application:test").unwrap();
    let raised = model(&|env| {
        env.insert(
            "KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE".to_owned(),
            json!("4096"),
        );
    });
    let error = validate_model("nginx", &raised, "application:test").unwrap_err();
    assert!(error.to_string().contains("MAX_PER_SOURCE"), "{error}");
    for missing in [
        model(&|env| {
            env.remove(exempt);
        }),
        model(&|env| {
            env.insert(exempt.to_owned(), json!(" "));
        }),
    ] {
        let error = validate_model("nginx", &missing, "application:test").unwrap_err();
        assert!(error.to_string().contains(exempt), "{error}");
    }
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

    let mut undeclared = hardened("application:test");
    undeclared["environment"]
        .as_object_mut()
        .unwrap()
        .remove("KXED__SECURITY__TRUSTED_PROXY__POLICY");
    let model = json!({"services": {"app": undeclared}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(error.to_string().contains("=peer"), "{error}");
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
fn accepts_every_process_bootstrap_variable_and_rejects_other_single_underscore_names() {
    let mut app = hardened("application:test");
    app["environment"]["KXED_CREDENTIALS_KEY"] = json!("");
    app["environment"]["KXED_LOG_FORMAT"] = json!("json");
    let model = json!({"services": {"app": app.clone()}});
    validate_model("n1", &model, "application:test").unwrap();
    app["environment"]["KXED_APP_KEY"] = json!("");
    let model = json!({"services": {"app": app}});
    let error = validate_model("n1", &model, "application:test").unwrap_err();
    assert!(
        error.to_string().contains("unsupported configuration key"),
        "{error}"
    );
}

#[test]
fn the_credentials_key_is_only_interpolated_from_the_runner_environment() {
    for accepted in [
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY=${KXED_CREDENTIALS_KEY:-}", "KXED_ENV=production"]}}}),
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY="]}}}),
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY"]}}}),
        json!({"services": {"app": {"environment": {"KXED_CREDENTIALS_KEY": null}}}}),
    ] {
        validate_uninterpolated_keys("n1", &accepted).unwrap();
    }
    for literal in [
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY=c2VjcmV0LWtleQ=="]}}}),
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY=${A}literal${B}"]}}}),
        json!({"services": {"app": {"environment": ["KXED_CREDENTIALS_KEY=${KXED_CREDENTIALS_KEY:-c2VjcmV0}"]}}}),
        json!({"services": {"app": {"environment": {"KXED_CREDENTIALS_KEY": "q+8/Zm9v="}}}}),
    ] {
        let error = validate_uninterpolated_keys("n1", &literal).unwrap_err();
        assert!(
            error.to_string().contains("KXED_CREDENTIALS_KEY"),
            "{error}"
        );
    }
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
