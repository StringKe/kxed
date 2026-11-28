use super::{parse, validate, Listener, Network, Preset, Workload};

#[test]
fn parses_the_supported_environment_subset() {
    let env = parse("KXED_ENV=production\nKXED__FABRIC__SEEDS=\n").unwrap();
    assert_eq!(env["KXED_ENV"], "production");
    assert_eq!(env["KXED__FABRIC__SEEDS"], "");
}

#[test]
fn rejects_shell_evaluation_syntax() {
    let error = parse("KXED_ENV=$(touch-pwned)\n").unwrap_err();
    assert!(error.to_string().contains("strict KEY=value subset"));
}

#[test]
fn rejects_duplicate_keys() {
    let error = parse("KXED_ENV=production\nKXED_ENV=test\n").unwrap_err();
    assert!(error.to_string().contains("duplicates KXED_ENV"));
}

#[test]
fn rejects_quoted_values() {
    let error = parse("KXED_ENV=\"production\"\n").unwrap_err();
    assert!(error.to_string().contains("strict KEY=value subset"));
}

fn preset(network: Network, workload: Workload) -> Preset {
    Preset {
        file: "fixture.env",
        network,
        workload,
        listener: Listener::None,
    }
}

fn background(extra: &str) -> String {
    format!(
        "KXED_ENV=production\n\
         KXED__SERVER__PUBLIC__ENABLED=false\n\
         KXED__TASKS__EXECUTION__ENABLED=true\n\
         KXED__TASKS__CONCURRENCY=256\n\
         KXED__TASKS__SCHEDULING__ENABLED=true\n\
         KXED__FABRIC__CLUSTER__ID=kxed-production\n\
         KXED__FABRIC__CLUSTER__BIND=0.0.0.0:7900\n\
         KXED__FABRIC__GOSSIP__BIND=0.0.0.0:7901\n\
         KXED__FABRIC__CLUSTER__ADVERTISE=10.0.1.10:7900\n\
         KXED__FABRIC__GOSSIP__ADVERTISE=10.0.1.10:7901\n\
         KXED__FABRIC__SEEDS=kxed-seed.internal:7901\n\
         KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache,session,rate_limit\n\
         KXED__SERVER__HTTP__BIND=127.0.0.1:8080\n\
         {extra}"
    )
}

const OPERATIONS: &str =
    "KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090\nKXED_CONFIG_DIR=/etc/kxed/config\n";

fn background_check(expected: &str) -> anyhow::Result<()> {
    let source = background(&format!("{OPERATIONS}{expected}"));
    validate(
        &parse(&source).unwrap(),
        &preset(Network::Distributed, Workload::Background),
    )
}

/// quorum 由 expected_nodes 推出；显式写出的 quorum 仍要是严格多数派且不超过 expected_nodes。
#[test]
fn a_distributed_preset_declares_expected_nodes_with_a_majority_quorum() {
    background_check("KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n").unwrap();
    background_check(
        "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\nKXED__FABRIC__PLACEMENT__QUORUM=3\n",
    )
    .unwrap();
    for (case, extra, needle) in [
        ("missing", "", "steady-state process count"),
        (
            "explicit quorum is half",
            "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=6\nKXED__FABRIC__PLACEMENT__QUORUM=3\n",
            "strict majority",
        ),
        (
            "explicit quorum exceeds",
            "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2\nKXED__FABRIC__PLACEMENT__QUORUM=3\n",
            "strict majority",
        ),
        (
            "a single expected node cannot carry seeds",
            "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=1\n",
            "at least 2",
        ),
    ] {
        let error = background_check(extra).unwrap_err().to_string();
        assert!(error.contains(needle), "{case}: {error}");
    }
}

#[test]
fn a_split_role_declares_a_mounted_secret_directory_and_a_loopback_operations_port() {
    let source = background(
        "KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090\nKXED_CONFIG_DIR=/etc/kxed/config\nKXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n",
    );
    let env = parse(&source).unwrap();
    validate(&env, &preset(Network::Distributed, Workload::Background)).unwrap();
}

#[test]
fn accepts_every_process_bootstrap_variable_and_rejects_other_single_underscore_names() {
    background_check("KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\nKXED_LOG_FORMAT=json\n").unwrap();
    let error =
        background_check("KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\nKXED_APP_KEY=base64-key\n")
            .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("outside the unified Config Repository"),
        "{error}"
    );
}

#[test]
fn rejects_a_literal_psk_in_the_environment_file() {
    let source = background(
        "KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090\n\
         KXED_CONFIG_DIR=/etc/kxed/config\n\
         KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n\
         KXED__FABRIC__PSK=shared-cluster-secret\n",
    );
    let env = parse(&source).unwrap();
    let error = validate(&env, &preset(Network::Distributed, Workload::Background)).unwrap_err();
    assert!(error.to_string().contains("KXED__FABRIC__PSK"), "{error}");
}

#[test]
fn rejects_a_literal_credentials_key_in_the_environment_file() {
    let error = background_check(
        "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\nKXED_CREDENTIALS_KEY=c2VjcmV0LWtleQ\n",
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("KXED_CREDENTIALS_KEY"),
        "{error}"
    );
    let error = parse("KXED_CREDENTIALS_KEY=q+8/Zm9v=\n").unwrap_err();
    assert!(
        error.to_string().contains("strict KEY=value subset"),
        "{error}"
    );
}

#[test]
fn rejects_every_deployment_secret_in_the_environment_file() {
    use crate::support::config_layer::{MESH_SECRETS, RUNTIME_SECRETS};
    for key in MESH_SECRETS.iter().chain(&RUNTIME_SECRETS) {
        let error = background_check(&format!(
            "KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n{key}=c2VjcmV0LWtleQ\n"
        ))
        .unwrap_err();
        assert!(error.to_string().contains(key), "{error}");
    }
}

#[test]
fn a_proxied_preset_must_rate_limit_by_the_forwarded_client_address() {
    let source = "KXED_ENV=production\n\
         KXED_CONFIG_DIR=/etc/kxed/config\n\
         KXED__FABRIC__CLUSTER__ID=kxed-production\n\
         KXED__FABRIC__SEEDS=\n\
         KXED__SERVER__HTTP__BIND=127.0.0.1:8080\n\
         KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090\n\
         KXED__SERVER__TCP__LISTENERS__MAIN__BIND=127.0.0.1:19443\n\
         KXED__SERVER__UDP__LISTENERS__MAIN__BIND=127.0.0.1:19444\n\
         KXED__TASKS__CONCURRENCY=256\n";
    let nginx = Preset {
        file: "fixture.env",
        network: Network::Local,
        workload: Workload::App,
        listener: Listener::Nginx,
    };
    let error = validate(&parse(source).unwrap(), &nginx).unwrap_err();
    assert!(error.to_string().contains("TRUSTED_PROXY"), "{error}");
    let trusted = format!("{source}KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers\n");
    validate(&parse(&trusted).unwrap(), &nginx).unwrap();
    let unmanaged = trusted.replace("KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090\n", "");
    let error = validate(&parse(&unmanaged).unwrap(), &nginx).unwrap_err();
    assert!(error.to_string().contains("MANAGEMENT__BIND"), "{error}");
    let retired = trusted.replace("TCP__LISTENERS__MAIN__BIND", "TCP__BIND");
    let error = validate(&parse(&retired).unwrap(), &nginx).unwrap_err();
    assert!(error.to_string().contains("TCP__"), "{error}");
}

/// 多实例对外服务 HTTP 时进程内 session 与限流按进程分裂，public preset 只承认 cache；退役的资源模式键被拒绝。
#[test]
fn a_replicated_public_preset_acknowledges_only_the_process_local_cache() {
    let public = |extra: &str| {
        format!(
            "KXED_ENV=production\n\
             KXED__SERVER__PUBLIC__ENABLED=true\n\
             KXED__TASKS__EXECUTION__ENABLED=false\n\
             KXED__TASKS__SCHEDULING__ENABLED=false\n\
             KXED__FABRIC__CLUSTER__ID=kxed-production\n\
             KXED__FABRIC__CLUSTER__BIND=0.0.0.0:7900\n\
             KXED__FABRIC__GOSSIP__BIND=0.0.0.0:7901\n\
             KXED__FABRIC__CLUSTER__ADVERTISE=10.0.1.10:7900\n\
             KXED__FABRIC__GOSSIP__ADVERTISE=10.0.1.10:7901\n\
             KXED__FABRIC__SEEDS=kxed-seed.internal:7901\n\
             KXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n\
             KXED__SERVER__HTTP__BIND=127.0.0.1:8080\n\
             {OPERATIONS}{extra}"
        )
    };
    let check = |extra: &str| {
        validate(
            &parse(&public(extra)).unwrap(),
            &preset(Network::Distributed, Workload::Public),
        )
    };
    check("KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache\n").unwrap();
    for extra in [
        "",
        "KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache,session\n",
        "KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache\nKXED__RESOURCES__MODE=external\n",
    ] {
        let error = check(extra).unwrap_err().to_string();
        assert!(
            error.contains("ALLOW_PROCESS_LOCAL") || error.contains("RESOURCES__MODE"),
            "{extra}: {error}"
        );
    }
}

#[test]
fn rejects_publishing_the_operations_port_beyond_loopback() {
    let source = background(
        "KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090\nKXED_CONFIG_DIR=/etc/kxed/config\nKXED__FABRIC__PLACEMENT__EXPECTED_NODES=4\n",
    );
    let env = parse(&source).unwrap();
    let error = validate(&env, &preset(Network::Distributed, Workload::Background)).unwrap_err();
    assert!(
        error.to_string().contains("KXED__SERVER__MANAGEMENT__BIND"),
        "{error}"
    );
}
