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
