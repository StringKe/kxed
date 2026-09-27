use super::{validate_config_layer, validate_public_bindings};
use serde_yaml_ng::Value;
use std::collections::HashMap;

fn value(text: &str) -> Value {
    serde_yaml_ng::to_value(serde_json::json!({ "value": text })).unwrap()
}

fn bindings(component: &str, http_bind: &str, port_names: &[&str]) -> anyhow::Result<()> {
    let http = value(http_bind);
    let tcp = value("0.0.0.0:9443");
    let udp = value("0.0.0.0:9444");
    let mut env = HashMap::from([("KXED__SERVER__HTTP__BIND", &http)]);
    if component != "background" {
        env.insert("KXED__SERVER__TCP__BIND", &tcp);
        env.insert("KXED__SERVER__UDP__BIND", &udp);
    }
    validate_public_bindings(&env, port_names, Some(component), "kxed-test")
}

#[test]
fn background_operations_listener_stays_on_loopback() {
    bindings("background", "127.0.0.1:8080", &["management"]).unwrap();
    for (bind, ports) in [
        ("0.0.0.0:8080", &["management"][..]),
        ("127.0.0.1:8080", &["http", "management"][..]),
    ] {
        let error = bindings("background", bind, ports).unwrap_err().to_string();
        assert!(error.contains("on loopback"), "{error}");
    }
}

/// 换配置目录会丢掉 image 基础层，同一 image 在各拓扑下的 cookie、容量与超时就不再一致。
#[test]
fn secrets_overlay_the_image_config_instead_of_replacing_it() {
    let container = |path: &str| {
        serde_yaml_ng::to_value(serde_json::json!({
            "volumeMounts": [{"name": "resources", "mountPath": path, "readOnly": true}]
        }))
        .unwrap()
    };
    let overlay = container("/etc/kxed/environments/production");
    validate_config_layer(&overlay, &HashMap::new(), "kxed-test").unwrap();
    let replaced = value("/run/kxed-config");
    let env = HashMap::from([("KXED_CONFIG_DIR", &replaced)]);
    for (container, env) in [
        (&overlay, &env),
        (&container("/run/kxed-config"), &HashMap::new()),
    ] {
        let error = validate_config_layer(container, env, "kxed-test")
            .unwrap_err()
            .to_string();
        assert!(error.contains("image config base layer"), "{error}");
    }
}

#[test]
fn public_workloads_keep_the_http_listener_on_every_interface() {
    let ports = ["http", "business-tcp", "business-udp", "management"];
    bindings("public", "0.0.0.0:8080", &ports).unwrap();
    let error = bindings("public", "127.0.0.1:8080", &ports)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("must retain the operations HTTP listener"),
        "{error}"
    );
}
