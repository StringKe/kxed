use super::super::{alerts, code_names, command_verbs, config_names, doc_names};
use super::super::{env_names, metric_names, naming_exceptions};
use std::collections::{BTreeMap, BTreeSet};

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn every_rule_exception_is_explained_in_the_naming_exception_table() {
    let naming = "# 命名规范\n\n## 10. 例外表\n\n| 名字 | 规则 | 理由 |\n| --- | --- | --- |\n| `AppErr` | 错误类型后缀 | 核心名字 |\n| `kxed-bench`、`kxed-fuzz` | package 名 | 已定结构 |\n";
    assert!(naming_exceptions::check(naming, &["AppErr", "kxed-bench", "kxed-fuzz"]).is_empty());
    assert_eq!(
        naming_exceptions::check(naming, &["AppErr", "Watchdog"]),
        [
            "docs/maintainers/NAMING.md: the exception `Watchdog` in tools/xtask/src/code_shape/naming/exceptions.rs has no row in the 例外表; write why it is exempt"
        ]
    );
    assert_eq!(
        naming_exceptions::check("# 命名规范\n", &["AppErr"]).len(),
        1
    );
}

#[test]
fn document_and_script_names_follow_their_kind() {
    let markdown = [
        "docs/maintainers/RELIABILITY.md",
        "docs/guide/06-residents.md",
        "plugins/search/docs/SYNC.md",
        ".github/pull_request_template.md",
        "CHANGELOG.md",
    ];
    assert!(doc_names::check(&markdown, &["deploy/compose/smoke.sh"]).is_empty());
    let bad = ["docs/known_issues.md"];
    assert_eq!(
        doc_names::check(&bad, &["tests/deploy/wait_app.sh"]),
        [
            "docs/known_issues.md: standalone documents are named UPPER-KEBAB.md; rename it to KNOWN-ISSUES.md",
            "tests/deploy/wait_app.sh: scripts are named in lowercase kebab-case, for example wait-app.sh",
        ]
    );
}

#[test]
fn compose_host_variables_carry_the_config_key_name() {
    let compose = "    environment:\n      KXED__APP__KEY: ${KXED__APP__KEY:-}\n      KXED__FABRIC__CLUSTER__ADVERTISE: ${KXED_PUBLIC_IP:-172.31.0.10}:7900\n      - KXED__AUTH__JWT__SECRET=${KXED_AUTH_JWT_SECRET}\n";
    assert_eq!(
        env_names::compose_failures("deploy/compose/n1/compose.yaml", compose),
        [
            "deploy/compose/n1/compose.yaml:4: `KXED__AUTH__JWT__SECRET` is filled from host variable `KXED_AUTH_JWT_SECRET`; name the host variable `KXED__AUTH__JWT__SECRET` too"
        ]
    );
}

#[test]
fn production_code_reads_only_bootstrap_single_underscore_variables() {
    let source = "const FORMAT_VARIABLE: &str = \"KXED_LOG_FORMAT\";\nlet url = std::env::var(\"KXED_REDIS_URL\");\nconst KEEP: &str = \"KXED_TEST_SEAORM_KEEP_DATABASE\";\nconst CHROME: &str = \"KXED_BROWSER_CHROME\";\n// std::env::var(\"KXED_OLD\")\nif details.contains(\"KXED_CONFLICT\") {}\n#[cfg(test)]\nmod tests {\n    fn read() { std::env::var(\"KXED_TEST_SEARCH_DATABASE_URL\"); }\n}\n";
    assert_eq!(
        env_names::reader_failures("plugins/x/src/lib.rs", source),
        [
            "plugins/x/src/lib.rs:2: reads `KXED_REDIS_URL`; set config keys through `KXED__<NS>__<PATH>`, single-underscore names are only KXED_ENV, KXED_CONFIG_DIR, KXED_ENV_FILE, KXED_LOG_FORMAT, KXED_BUILD_REVISION, KXED_CREDENTIALS_KEY, KXED_CREDENTIALS_KEY_FILE"
        ]
    );
}

#[test]
fn operator_document_code_blocks_use_only_allowed_single_underscore_variables() {
    let readme = "按下面写：\n\n```bash\nKXED_ENV=production KXED_HTTP_PORT=18080 KXED_DEPLOY_DOCKER=docker\n: \"${REDIS_URL:?}\" \"${KXED_IMAGE_DIGEST:?}\" \"$KXED_TEST_DEPLOY_RUNTIME_CONTEXT\"\nprintf '%s' \"$KXED_REDIS_URL\"\nexport KXED_RUNTIME_CONTEXT=kind KXED__REDIS__URL=redis://r\n```\n\n正文里的 `$KXED_ORDERS_TOKEN` 不在代码块里。\n";
    assert_eq!(
        env_names::document_failures("deploy/ec2/README.md", readme),
        [
            "deploy/ec2/README.md:6: `KXED_REDIS_URL` looks like a config variable; set config keys as `KXED__<NS>__<PATH>`, name a shell-local value without the `KXED_` prefix, and a test input `KXED_TEST_<domain>_*`",
            "deploy/ec2/README.md:7: `KXED_RUNTIME_CONTEXT` looks like a config variable; set config keys as `KXED__<NS>__<PATH>`, name a shell-local value without the `KXED_` prefix, and a test input `KXED_TEST_<domain>_*`",
        ]
    );
}

#[test]
fn config_keys_use_the_fixed_time_and_switch_words() {
    let good = set(&[
        "fabric.session.retire_timeout",
        "cache.time_to_idle",
        "tasks.results.ttl",
        "fabric.cluster.id",
        "fly.accounts.previous_totp_keys",
        "KXED__APP__KEY",
    ]);
    assert!(config_names::check(&good).is_empty());
    let bad = set(&[
        "redis.connection_timeout",
        "livecell.forward.max_inflight",
        "livecell.forward.connection_ttl",
        "fly.accounts.totp_previous_keys",
        "x.disable_csrf",
        "fabric.cluster_id",
        "fabric.cluster.bind",
    ]);
    assert_eq!(
        config_names::check(&bad),
        [
            "config key `fabric.cluster_id` sits beside the table `fabric.cluster`; move it to `fabric.cluster.id` (docs/maintainers/NAMING.md section 5)",
            "config key `fly.accounts.totp_previous_keys` puts `previous` inside the name; rotated values are `previous_<plural>` (docs/maintainers/NAMING.md section 5)",
            "config key `livecell.forward.connection_ttl` ends with `_ttl`; write bare `ttl` for a stored record's expiry, `*_lifetime` for a credential or `*_idle_timeout` for idleness (docs/maintainers/NAMING.md section 5)",
            "config key `livecell.forward.max_inflight` writes `inflight`; write `in_flight` (docs/maintainers/NAMING.md section 5)",
            "config key `redis.connection_timeout` ends with `connection_timeout`; write `connect_timeout` (docs/maintainers/NAMING.md section 5)",
            "config key `x.disable_csrf` is a negative switch; use `enabled`, `allow_*` or `require_*` (docs/maintainers/NAMING.md section 5)",
        ]
    );
}

#[test]
fn error_codes_carry_a_domain_and_end_with_a_situation_word() {
    let good = set(&[
        "database_failed",
        "app_error",
        "http_client_server_error",
        "http_client_timeout",
        "fly_account_service_mismatch",
        "authentication_invalid_guard",
        "invalid_request_path",
        "invalid_password",
        "signature_invalid",
        "tenant_invalid_route",
        "maintenance_invalid",
        "task_invalid_page",
        "task_no_executor",
        "task_unreadable",
        "source_busy",
        "usage",
        "account_referenced",
    ]);
    assert!(
        code_names::check(&good).is_empty(),
        "{:?}",
        code_names::check(&good)
    );
    assert_eq!(
        code_names::check(&set(&[
            "object_store_error",
            "task_panicked",
            "conflicting_credentials",
            "task_results_full",
            "webhook_secret_invalid",
            "page_gone",
            "invalid_signature",
            "invalid_tenant_route",
        ])),
        [
            "error code `conflicting_credentials` has no domain prefix, is not `invalid_<thing>` and is not in a whitelist (docs/maintainers/NAMING.md section 6)",
            "error code `invalid_signature` puts a domain word after `invalid_`; write `<domain>_invalid_<thing>`, or `<domain>_invalid` when the thing is the domain (docs/maintainers/NAMING.md section 6)",
            "error code `invalid_tenant_route` puts a domain word after `invalid_`; write `<domain>_invalid_<thing>`, or `<domain>_invalid` when the thing is the domain (docs/maintainers/NAMING.md section 6)",
            "error code `object_store_error` ends with `_error`; end it with `_failed`, or `_internal` for a defect (docs/maintainers/NAMING.md section 6)",
            "error code `page_gone` has no domain prefix, is not `invalid_<thing>` and is not in a whitelist (docs/maintainers/NAMING.md section 6)",
            "error code `task_panicked` ends with `_panicked`; end it with `_panic` (docs/maintainers/NAMING.md section 6)",
            "error code `task_results_full` does not end with a situation word (docs/maintainers/NAMING.md section 6)",
            "error code `webhook_secret_invalid` does not end with a situation word (docs/maintainers/NAMING.md section 6)",
        ]
    );
}

#[test]
fn error_codes_are_collected_from_with_code_and_code_functions() {
    let source = "const BUSY: &str = \"queue_busy\";\nconst LABEL: &str = \"queue_label\";\nfn kind(&self) -> &'static str { match self { A => \"value\" } }\nimpl CallFailure for E {\n    fn code(&self) -> &'static str {\n        match self {\n            Self::A => \"queue_closed\",\n            Self::B { .. } => BUSY,\n        }\n    }\n}\nfn reject() -> AppErr { AppErr::new(s, m).with_code(\"queue_full\") }\n#[cfg(test)]\nmod tests {\n    fn x() { y.with_code(\"test_only\"); }\n}\n";
    assert_eq!(
        code_names::collect(source, &code_names::Constants::new()),
        set(&["queue_busy", "queue_closed", "queue_full"])
    );
}

#[test]
fn naming_lists_every_word_the_code_check_reads() {
    let mut naming = String::new();
    for (label, words) in [
        ("域词：", code_names::DOMAINS),
        ("情形词：", code_names::SITUATIONS),
        ("HTTP 通用白名单：", code_names::GENERAL),
        ("账户白名单（auth 与 Fly 共用）：", code_names::ACCOUNT),
        ("WebSocket 事件白名单：", code_names::SOCKET),
        ("命令白名单：", code_names::COMMAND),
    ] {
        let listed: Vec<String> = words.iter().map(|word| format!("`{word}`")).collect();
        naming.push_str(&format!("{label}{}。\n\n", listed.join("、")));
    }
    assert!(code_names::listed(&naming).is_empty());
    let drifted = naming
        .replace("`busy`、", "")
        .replace("命令白名单：", "命令白名单：`teapot`、");
    assert_eq!(
        code_names::listed(&drifted),
        [
            "docs/maintainers/NAMING.md: `busy` is checked by docs_check/code_names.rs but missing from the `情形词：` line",
            "docs/maintainers/NAMING.md: `busy` is checked by docs_check/code_names.rs but missing from the `HTTP 通用白名单：` line",
            "docs/maintainers/NAMING.md: `teapot` on the `命令白名单：` line is not in docs_check/code_names.rs",
        ]
    );
}

#[test]
fn metric_names_use_singular_outcomes_and_in_flight() {
    let good = set(&[
        "kxed_http_request_in_flight",
        "kxed_fabric_tell_reject_total",
        "kxed_event_in_flight_bytes",
        "kxed_session_evict_total",
        "kxed_database_pool_exhaustion_total",
        "kxed_http_responses_total",
        "kxed_i18n_miss_total",
        "kxed_presence_delivery_miss_total",
        "kxed_auth_unavailable_total",
        "kxed_fabric_tell_busy_total",
        "kxed_fabric_ask_table_full_total",
        "kxed_core",
    ]);
    assert!(metric_names::check(&good).is_empty());
    assert_eq!(
        metric_names::check(&set(&[
            "kxed_fabric_ask_inflight",
            "kxed_http_requests_in_flight",
            "kxed_i18n_missing_total",
            "kxed_livecell_navigation_unavailability_total",
            "kxed_livecell_push_dropped_total",
            "kxed_session_evicted_total",
            "kxed_task_pending_total",
            "kxed_task_unexplained_total"
        ])),
        [
            "metric `kxed_fabric_ask_inflight` writes `inflight`; write `in_flight` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_http_requests_in_flight` puts the plural `requests` before `_in_flight`; the subject is singular (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_i18n_missing_total` ends with `_missing_total`; write `_miss_total` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_livecell_navigation_unavailability_total` ends with `_unavailability_total`; write `_unavailable_total` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_livecell_push_dropped_total` ends with `_dropped_total`; write `_drop_total` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_session_evicted_total` ends with `_evicted_total`; write `_evict_total` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_task_pending_total` ends with the participle `pending`; write the base verb or a noun before `_total` (docs/maintainers/NAMING.md section 7)",
            "metric `kxed_task_unexplained_total` ends with the past participle `unexplained`; write the base verb or a noun before `_total` (docs/maintainers/NAMING.md section 7)",
        ]
    );
}

#[test]
fn object_count_gauges_end_with_a_plural_noun() {
    let good = set(&[
        "kxed_connection_limit",
        "kxed_connection_in_flight",
        "kxed_connection_registry_entries",
        "kxed_udp_binding_limit",
        "kxed_udp_bindings",
        "kxed_plugin_ready",
        "kxed_session_store_degraded",
        "kxed_placement_quorum_agreeing_members",
        "kxed_placement_quorum_size",
        "kxed_database_pool_connection_limit",
        "kxed_placement_fence_skew_max_seconds",
        "kxed_notify_dead_letter_failed",
        "kxed_connections_total",
    ]);
    assert!(metric_names::check(&good).is_empty());
    let state = "a count of objects ends with a plural noun, and an adjective or participle ending is only for a 1/0 gauge listed in SWITCHES of docs_check/metric_names.rs (docs/maintainers/NAMING.md section 7)";
    assert_eq!(
        metric_names::check(&set(&[
            "kxed_connection_registered",
            "kxed_placement_quorum_agreeing",
            "kxed_placement_quorum_required",
            "kxed_resident_active",
            "kxed_udp_bindings_open"
        ])),
        [
            format!(
                "metric `kxed_connection_registered` ends with the state word `registered`; {state}"
            ),
            format!(
                "metric `kxed_placement_quorum_agreeing` ends with the state word `agreeing`; {state}"
            ),
            format!(
                "metric `kxed_placement_quorum_required` ends with the state word `required`; {state}"
            ),
            format!("metric `kxed_resident_active` ends with the state word `active`; {state}"),
            format!("metric `kxed_udp_bindings_open` ends with the state word `open`; {state}"),
        ]
    );
}

#[test]
fn a_limit_gauge_ends_with_limit_rather_than_max() {
    assert_eq!(
        metric_names::check(&set(&["kxed_database_pool_max_connections"])),
        [
            "metric `kxed_database_pool_max_connections` writes a limit as `_max_connections`; write `_<singular subject>_limit` (docs/maintainers/NAMING.md section 7)"
        ]
    );
}

#[test]
fn command_paths_end_with_an_action_and_destructive_actions_are_marked() {
    let shipped: BTreeMap<String, bool> = [
        ("serve", false),
        ("auth session revoke", true),
        ("search status", false),
        ("fly user password", false),
        ("rpc ts", false),
        ("vite plugin", false),
    ]
    .into_iter()
    .map(|(path, destructive)| (path.to_owned(), destructive))
    .collect();
    assert!(command_verbs::check(&shipped, &set(&["token issue"])).is_empty());
    let bad: BTreeMap<String, bool> = [
        ("auth sessions", false),
        ("notify dead purge", false),
        ("orders ts", false),
    ]
    .into_iter()
    .map(|(path, destructive)| (path.to_owned(), destructive))
    .collect();
    let failures = command_verbs::check(&bad, &set(&["token"]));
    assert_eq!(failures.len(), 4, "{failures:?}");
    assert!(
        failures[0]
            .starts_with("command `auth sessions` ends with `sessions`, which is not an action")
    );
    assert_eq!(
        failures[1],
        "command `notify dead purge` ends with `purge` but is not marked destructive; add `destructive` to its #[command(..)]"
    );
    assert!(
        failures[2].starts_with("command `orders ts` ends with `ts`"),
        "a language target only ends an rpc command"
    );
    assert!(failures[3].starts_with("command `token` has a single segment"));
}

#[test]
fn alert_names_are_kxed_domain_subject_state() {
    let rule = |alert: &str, expr: &str| (alert.to_owned(), expr.to_owned());
    let rules = BTreeMap::from([(
        "prometheus-rules.yaml".to_owned(),
        vec![
            rule(
                "KxedFabricInboundDropped",
                "increase(kxed_fabric_inbound_drop_total[5m]) > 0",
            ),
            rule(
                "KxedRuntimePanicked",
                "sum without (phase) (increase(kxed_task_panic_total[5m])) > 0",
            ),
            rule(
                "KxedResidentTickStuck",
                "(kxed_resident_tick_in_flight > 0) and (increase(kxed_resident_tick_total[10m]) == 0)",
            ),
            rule(
                "KxedHttp5xxRatioCritical",
                "rate(kxed_http_responses_total[5m]) > 0.25",
            ),
            rule(
                "KxedHttp5xxRatioHigh",
                "increase(kxed_http_responses_total[5m]) > 0.05",
            ),
            rule("Watchdog", "vector(1)"),
            rule(
                "KxedFabricInboundDrop",
                "rate(kxed_fabric_inbound_drop_total[5m]) > 0",
            ),
            rule("KxedBuildSkew", "count(kxed_build_info) > 1"),
            rule(
                "KxedSearchSyncStatusStale",
                "(increase(kxed_search_sync_status_failure_total[5m]) > 0)",
            ),
            rule("livecell_down", "up == 0"),
        ],
    )]);
    assert_eq!(
        alerts::names(&rules),
        [
            "deploy/observability/prometheus-rules.yaml: alert KxedFabricInboundDrop does not end with a state word listed in docs/maintainers/NAMING.md section 7",
            "deploy/observability/prometheus-rules.yaml: alert KxedBuildSkew does not end with a state word listed in docs/maintainers/NAMING.md section 7",
            "deploy/observability/prometheus-rules.yaml: alert KxedSearchSyncStatusStale does not end with a state word listed in docs/maintainers/NAMING.md section 7",
            "deploy/observability/prometheus-rules.yaml: alert KxedSearchSyncStatusStale fires on increase(..) > 0, so it ends with a past participle such as Failed or Dropped",
            "deploy/observability/prometheus-rules.yaml: alert livecell_down is not named Kxed<Domain><Subject><State>",
        ]
    );
    let silent = BTreeMap::from([(
        "prometheus-rules.yaml".to_owned(),
        vec![rule(
            "KxedPlacementPeerSilent",
            "increase(kxed_fabric_silent_total[5m]) > 0",
        )],
    )]);
    assert_eq!(
        alerts::names(&silent),
        [
            "deploy/observability/prometheus-rules.yaml: alert KxedPlacementPeerSilent fires on increase(..) > 0, so it ends with a past participle such as Failed or Dropped"
        ]
    );
}
