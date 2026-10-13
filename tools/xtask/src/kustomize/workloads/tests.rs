use super::{
    validate_config_layer, validate_environment, validate_ingress_trust, validate_public_bindings,
    Shape,
};
use crate::kustomize::operations::SHARED_BACKENDS;
use serde_yaml_ng::Value;
use std::collections::HashMap;

fn value(text: &str) -> Value {
    serde_yaml_ng::to_value(serde_json::json!({ "value": text })).unwrap()
}

fn bindings(component: &str, http_bind: &str, port_names: &[&str]) -> anyhow::Result<()> {
    listeners(component, http_bind, port_names, "LISTENERS__MAIN__BIND")
}

fn listeners(
    component: &str,
    http_bind: &str,
    port_names: &[&str],
    key: &str,
) -> anyhow::Result<()> {
    let http = value(http_bind);
    let tcp = value("0.0.0.0:9443");
    let udp = value("0.0.0.0:9444");
    let (tcp_key, udp_key) = (
        format!("KXED__SERVER__TCP__{key}"),
        format!("KXED__SERVER__UDP__{key}"),
    );
    let mut env = HashMap::from([("KXED__SERVER__HTTP__BIND", &http)]);
    if component != "background" {
        env.insert(tcp_key.as_str(), &tcp);
        env.insert(udp_key.as_str(), &udp);
    }
    validate_public_bindings(
        &env,
        port_names,
        Some(component),
        "kxed-test",
        Shape::FullBackend,
    )
}

/// 通用基座给自有应用复用：带 full-backend 的具名监听、session 或 security 设置时，没编入对应 plugin 的应用会预检失败。
#[test]
fn the_template_carries_no_full_backend_listener_or_plugin_setting() {
    let (http, tcp) = (value("0.0.0.0:8080"), value("0.0.0.0:9443"));
    let mut env = HashMap::from([("KXED__SERVER__HTTP__BIND", &http)]);
    let ports = ["http", "management"];
    validate_public_bindings(&env, &ports, Some("app"), "kxed", Shape::Template).unwrap();
    env.insert("KXED__SERVER__TCP__LISTENERS__MAIN__BIND", &tcp);
    let error = validate_public_bindings(&env, &ports, Some("app"), "kxed", Shape::Template)
        .unwrap_err()
        .to_string();
    assert!(error.contains("public TCP or UDP"), "{error}");
    let plain = app_environment(None);
    check_shape(&plain, Shape::Template).unwrap();
    let error = check_shape(&app_environment(Some("true")), Shape::Template)
        .unwrap_err()
        .to_string();
    assert!(error.contains("KXED__SESSION__COOKIE__SECURE"), "{error}");
    let local = value("cache");
    let env = HashMap::from([("KXED__FABRIC__ALLOW_PROCESS_LOCAL", &local)]);
    validate_ingress_trust(&env, Some("app"), false, true, "kxed", Shape::Template).unwrap();
    let mut entries = plain;
    entries.push(("KXED__SECURITY__TRUSTED_PROXY__POLICY", value("peer")));
    let error = check_shape(&entries, Shape::Template)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("KXED__SECURITY__TRUSTED_PROXY__POLICY"),
        "{error}"
    );
}

/// 旧键只是全部监听的缺省地址，部署资产必须写具名监听 `main`，否则改名后的监听不再对外。
#[test]
fn public_workloads_bind_the_named_main_listeners() {
    let ports = ["http", "business-tcp", "business-udp", "management"];
    let error = listeners("public", "0.0.0.0:8080", &ports, "BIND")
        .unwrap_err()
        .to_string();
    assert!(error.contains("named main listeners"), "{error}");
}

fn trust(entries: &[(&str, &str)], component: &str, behind_proxy: bool) -> anyhow::Result<()> {
    let values: Vec<(&str, Value)> = entries
        .iter()
        .map(|(key, text)| (*key, value(text)))
        .collect();
    let env: HashMap<&str, &Value> = values.iter().map(|(key, entry)| (*key, entry)).collect();
    validate_ingress_trust(
        &env,
        Some(component),
        behind_proxy,
        true,
        "kxed-test",
        Shape::FullBackend,
    )
}

#[test]
fn only_http_behind_an_ingress_trusts_forwarded_headers() {
    let policy = "KXED__SECURITY__TRUSTED_PROXY__POLICY";
    let local = "KXED__FABRIC__ALLOW_PROCESS_LOCAL";
    let exempt = "KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES";
    trust(
        &[
            (policy, "forwarded_headers"),
            (exempt, "10.244.0.0/16"),
            (local, "cache"),
        ],
        "app",
        true,
    )
    .unwrap();
    for sources in [None, Some("")] {
        let mut entries = vec![(policy, "forwarded_headers"), (local, "cache")];
        entries.extend(sources.map(|sources| (exempt, sources)));
        let error = trust(&entries, "app", true).unwrap_err().to_string();
        assert!(error.contains(exempt), "{entries:?}: {error}");
    }
    trust(&[(policy, "peer"), (local, "cache")], "app", false).unwrap();
    trust(&[(policy, "peer"), (local, "cache")], "background", true).unwrap();
    for (entries, component, behind_proxy) in [
        (vec![(policy, "peer"), (local, "cache")], "public", true),
        (
            vec![(policy, "forwarded_headers"), (local, "cache")],
            "app",
            false,
        ),
        (vec![(local, "cache")], "app", false),
    ] {
        let error = trust(&entries, component, behind_proxy)
            .unwrap_err()
            .to_string();
        assert!(error.contains(policy), "{entries:?}: {error}");
    }
    let error = trust(&[(policy, "peer")], "app", false)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("must declare KXED__FABRIC__ALLOW_PROCESS_LOCAL"),
        "{error}"
    );
    let error = trust(&[(policy, "peer"), (local, "cache,redis")], "app", false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("\"redis\""), "{error}");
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
    let secret_pod = pod(&[("resources", Some("kxed-resources"))]);
    let overlay = container(&[("resources", "/etc/kxed/environments/production")]);
    validate_config_layer(&overlay, &secret_pod, &HashMap::new(), "kxed-test").unwrap();
    let replaced = value("/run/kxed-config");
    let env = HashMap::from([("KXED_CONFIG_DIR", &replaced)]);
    let error = config_layer_error(&overlay, &secret_pod, &env);
    assert!(error.contains("image config base layer"), "{error}");
    let elsewhere = container(&[("resources", "/run/kxed-config")]);
    let error = config_layer_error(&elsewhere, &secret_pod, &HashMap::new());
    assert!(error.contains("image config base layer"), "{error}");
}

/// 同一路径若挂的不是 `kxed-resources`，或上级目录被整卷覆盖、基础文件被 subPath 替换，基础层或生产取值都会丢失。
#[test]
fn production_overlay_comes_from_the_resources_secret_without_shadowing_the_base() {
    let overlay = container(&[("resources", "/etc/kxed/environments/production")]);
    for other in [
        pod(&[("resources", Some("other-secret"))]),
        pod(&[("resources", None)]),
        pod(&[]),
    ] {
        let error = config_layer_error(&overlay, &other, &HashMap::new());
        assert!(error.contains("Secret kxed-resources"), "{error}");
    }
    let secret_pod = pod(&[("resources", Some("kxed-resources")), ("base", None)]);
    for shadow in [
        "/etc/kxed",
        "/etc/kxed/",
        "/etc/kxed/environments",
        "/etc/kxed/session.toml",
        "/etc/kxed/environments/staging.toml",
    ] {
        let shadowed = container(&[
            ("resources", "/etc/kxed/environments/production"),
            ("base", shadow),
        ]);
        let error = config_layer_error(&shadowed, &secret_pod, &HashMap::new());
        assert!(
            error.contains("image config base layer"),
            "{shadow}: {error}"
        );
    }
}

/// `envFrom` 引用的 ConfigMap 可带 `KXED_CONFIG_DIR`，静态合同看不到其中的键。
#[test]
fn environment_from_config_maps_or_secrets_is_rejected() {
    let secret_pod = pod(&[("resources", Some("kxed-resources"))]);
    for source in ["configMapRef", "secretRef"] {
        let overlay = serde_yaml_ng::to_value(serde_json::json!({
            "volumeMounts": [{"name": "resources", "mountPath": "/etc/kxed/environments/production", "readOnly": true}],
            "envFrom": [{ (source): {"name": "extra"} }],
        }))
        .unwrap();
        let error = config_layer_error(&overlay, &secret_pod, &HashMap::new());
        assert!(error.contains("instead of envFrom"), "{source}: {error}");
    }
}

fn container(mounts: &[(&str, &str)]) -> Value {
    let mounts: Vec<_> = mounts
        .iter()
        .map(|(name, path)| serde_json::json!({"name": name, "mountPath": path, "readOnly": true}))
        .collect();
    serde_yaml_ng::to_value(serde_json::json!({ "volumeMounts": mounts })).unwrap()
}

/// `None` 表示非 Secret 卷，例如整目录 ConfigMap。
fn pod(volumes: &[(&str, Option<&str>)]) -> Value {
    let volumes: Vec<_> = volumes
        .iter()
        .map(|(name, secret)| match secret {
            Some(secret) => serde_json::json!({"name": name, "secret": {"secretName": secret}}),
            None => serde_json::json!({"name": name, "configMap": {"name": "kxed-config"}}),
        })
        .collect();
    serde_yaml_ng::to_value(serde_json::json!({ "volumes": volumes })).unwrap()
}

fn config_layer_error(container: &Value, pod: &Value, env: &HashMap<&str, &Value>) -> String {
    validate_config_layer(container, pod, env, "kxed-test")
        .unwrap_err()
        .to_string()
}

fn app_environment(secure: Option<&str>) -> Vec<(&'static str, Value)> {
    let mut env = vec![
        ("KXED_ENV", value("production")),
        (
            "KXED__FABRIC__POD_IP",
            serde_yaml_ng::to_value(
                serde_json::json!({"valueFrom": {"fieldRef": {"fieldPath": "status.podIP"}}}),
            )
            .unwrap(),
        ),
        ("KXED__FABRIC__CLUSTER__BIND", value("0.0.0.0:7900")),
        ("KXED__FABRIC__GOSSIP__BIND", value("0.0.0.0:7901")),
        (
            "KXED__FABRIC__SEEDS",
            value("kxed-mesh.kxed.svc.cluster.local:7901"),
        ),
        ("KXED__FABRIC__PLACEMENT__EXPECTED_NODES", value("3")),
    ];
    if let Some(secure) = secure {
        env.push(("KXED__SESSION__COOKIE__SECURE", value(secure)));
    }
    env
}

fn full_backend_environment(secure: Option<&str>) -> Vec<(&'static str, Value)> {
    let mut env = app_environment(secure);
    env.extend(SHARED_BACKENDS.map(|key| (key, value("redis"))));
    env
}

fn environment_check(secure: Option<&str>) -> anyhow::Result<()> {
    check_entries(&full_backend_environment(secure))
}

/// 3 副本带 seeds 时进程内 session 与限流过不了预检；模板不带 Redis，写了 redis 会让自有应用启动失败。
#[test]
fn full_backend_workloads_select_redis_for_every_shared_backend() {
    for key in SHARED_BACKENDS {
        let mut entries = full_backend_environment(Some("true"));
        entries.retain(|(name, _)| *name != key);
        let error = check_entries(&entries).unwrap_err().to_string();
        assert!(error.contains(key), "{error}");
        let mut template = app_environment(None);
        template.push((key, value("redis")));
        let error = check_shape(&template, Shape::Template)
            .unwrap_err()
            .to_string();
        assert!(error.contains(key), "{error}");
    }
}

fn check_entries(entries: &[(&str, Value)]) -> anyhow::Result<()> {
    check_shape(entries, Shape::FullBackend)
}

fn check_shape(entries: &[(&str, Value)], shape: Shape) -> anyhow::Result<()> {
    let env: HashMap<&str, &Value> = entries.iter().map(|(key, entry)| (*key, entry)).collect();
    validate_environment(&env, Some("app"), "kxed-test", false, shape)
}

/// seeds 非空时 quorum 由 expected_nodes 推出；两者都缺时框架拒绝启动，门禁提前拦住。
#[test]
fn a_seeded_workload_derives_its_quorum_from_expected_nodes() {
    let mut entries = full_backend_environment(Some("true"));
    check_entries(&entries).unwrap();
    entries.retain(|(key, _)| *key != "KXED__FABRIC__PLACEMENT__EXPECTED_NODES");
    let error = check_entries(&entries).unwrap_err().to_string();
    assert!(error.contains("EXPECTED_NODES"), "{error}");
    entries.push(("KXED__FABRIC__PLACEMENT__QUORUM", value("2")));
    check_entries(&entries).unwrap();
}

/// `kxed-resources` Secret 整卷挂在 production 目录上，image 里 production/session.toml 的 `secure = true` 读不到。
#[test]
fn every_workload_marks_the_session_cookie_secure() {
    environment_check(Some("true")).unwrap();
    for secure in [None, Some("false")] {
        let error = environment_check(secure).unwrap_err().to_string();
        assert!(
            error.contains("KXED__SESSION__COOKIE__SECURE"),
            "{secure:?}: {error}"
        );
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
