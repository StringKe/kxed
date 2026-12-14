use super::{alerts, check, codes, metrics, sources, Tracked};
use std::collections::{BTreeMap, BTreeSet};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn production_sources_exclude_tests_and_comment_lines() {
    assert!(sources::is_production("crates/core/src/metrics.rs"));
    for path in [
        "crates/core/src/tests.rs",
        "crates/core/src/a_tests.rs",
        "crates/core/tests/a.rs",
        "tools/xtask/src/a.rs",
        "benchmark/src/a.rs",
        "crates/core/README.md",
    ] {
        assert!(!sources::is_production(path), "{path}");
    }
    let words = sources::scan(
        "// kxed_old_total\nwrite(\"kxed_ready\", x_kxed_no);\nlet task_store = 1;\n",
        &["kxed_", "task_"],
    );
    assert_eq!(words, set(&["kxed_ready", "task_store"]));
}

#[test]
fn produced_metrics_and_tabled_families_pass() {
    let produced = set(&[
        "kxed_ready",
        "kxed_http_request_duration_seconds",
        "kxed_core",
    ]);
    let table = set(&["kxed_ready", "kxed_http_request_duration_seconds"]);
    let prose = "`kxed_ready`、`kxed_ready == 0`、`kxed_ready{instance}`、`kxed_http_request_duration_seconds_bucket`、`kxed_core::App`、`kxed_audit_posts`、`kxed_livecell_*`、`kxed_`\n\n```text\nkxed_gone_total\n```\n";
    assert_eq!(
        metrics::check("a.md", prose, &produced, &table),
        Vec::<String>::new()
    );
}

#[test]
fn unknown_metrics_and_families_missing_from_the_design_table_fail() {
    let produced = set(&["kxed_ready", "kxed_task_reject_total"]);
    let table = set(&["kxed_ready"]);
    let prose = "`kxed_gone_total`\n\n`kxed_gone{x}`\n\n`kxed_task_reject_total{reason}` `kxed_task_reject_total`\n\n`kxed_task_reject_total_count`\n";
    assert_eq!(
        metrics::check("a.md", prose, &produced, &table),
        vec![
            "a.md:1: metric `kxed_gone_total` is not produced by any production source",
            "a.md:3: metric `kxed_gone` is not produced by any production source",
            "a.md:5: `kxed_task_reject_total{reason}` names family `kxed_task_reject_total`, which is missing from docs/concepts/DESIGN.md section 18.2",
            "a.md:7: `kxed_task_reject_total_count` names family `kxed_task_reject_total`, which is missing from docs/concepts/DESIGN.md section 18.2",
        ]
    );
    assert!(metrics::skipped("CHANGELOG.md") && !metrics::skipped("docs/reference/SPEC.md"));
}

#[test]
fn the_design_table_is_read_from_section_18_2_only() {
    let design = "## 18. Metrics\n\n### 18.2 Metrics\n\n| 领域 | Series |\n|---|---|\n| Runtime | `kxed_ready`、`kxed_plugin_ready{name}` |\n\n### 18.3 Logging\n\n| a | b |\n|---|---|\n| x | `kxed_log_total` |\n";
    assert_eq!(
        metrics::design_table(design),
        set(&["kxed_ready", "kxed_plugin_ready"])
    );
}

const FAILURE_SOURCE: &str = "#[serde(rename_all = \"snake_case\")]\npub(super) const INTERNAL: &str = \"task_internal\";\nfn code(&self) -> &'static str {\n    match self {\n        Self::Closed => \"task_closed\",\n        Self::Store(e) => storage(e),\n        Self::Panic => \"task_panicked\",\n        Self::Other => INTERNAL,\n    }\n}\n#[cfg(test)]\nmod tests {\n    const X: &str = \"task_only_in_tests\";\n    fn f() { match 1 { _ => \"task_test_case\" }; }\n}\n";

#[test]
fn error_codes_are_the_match_and_const_literals_before_the_tests() {
    assert_eq!(
        codes::codes(FAILURE_SOURCE),
        set(&["task_closed", "task_internal", "task_panicked"])
    );
}

const WITH_CODE_SOURCE: &str = "/// ```\n/// AppErr::new(s, m).with_code(\"doc_example\")\n/// ```\nfn reject() -> AppErr {\n    AppErr::new(s, m).with_code(\"invalid_json\")\n}\n// .with_code(\"commented_out\")\nconst MESSAGE: &str = \"not a code\";\n";

#[test]
fn files_with_code_or_with_code_literals_are_sources_and_comments_are_not() {
    assert!(codes::is_source(FAILURE_SOURCE));
    assert!(codes::is_source(WITH_CODE_SOURCE));
    assert_eq!(codes::codes(WITH_CODE_SOURCE), set(&["invalid_json"]));
    let documented_only =
        "/// fn code(&self) -> &'static str { \"busy\" }\n/// .with_code(\"x\")\n";
    assert!(!codes::is_source(documented_only));
    let optional = "const fn code(self) -> Option<&'static str> {\n    match self { Self::A => Some(\"403\") }\n}\n";
    assert!(!codes::is_source(optional));
    let in_tests = "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { AppErr::new(s, m).with_code(\"order_paid\"); }\n}\n";
    assert!(!codes::is_source(in_tests));
    let external_tests = "#[cfg(test)]\nmod tests;\nconst UNCODED: &str = \"app_error\";\nfn code(&self) -> &'static str {\n    UNCODED\n}\n";
    assert!(codes::is_source(external_tests));
    assert_eq!(codes::codes(external_tests), set(&["app_error"]));
}

#[test]
fn documented_codes_and_known_identifiers_pass() {
    let produced = set(&["task_closed", "commit_unknown", "resident_busy"]);
    let spec = "| 情形 | code |\n|---|---|\n| 关闭 | `task_closed` |\n\n响应体 `{\"error\":\"commit_unknown\"}`；`task_store` 是 builder 方法，`task_` 是前缀。\n".to_owned();
    let resident = "`resident_busy`、`resident_hosting`\n".to_owned();
    let documents = [
        ("docs/reference/SPEC.md", spec),
        ("capabilities/resident/docs/RESIDENT.md", resident),
    ];
    assert_eq!(
        codes::check(
            &produced,
            &documents,
            &set(&["task_store", "resident_hosting"])
        ),
        Vec::<String>::new()
    );
}

#[test]
fn undocumented_and_stale_codes_fail() {
    let produced = set(&["task_closed", "task_panicked"]);
    let documents = [(
        "docs/reference/SPEC.md",
        "`task_closed`\n\n`task_renamed_away`\n".to_owned(),
    )];
    assert_eq!(
        codes::check(&produced, &documents, &BTreeSet::new()),
        vec![
            "docs/reference/SPEC.md:3: `task_renamed_away` is not an error code or identifier in the production sources",
            "error code `task_panicked` is not documented in docs/reference/SPEC.md, crates/runtime/docs/TASK.md, crates/runtime/docs/EVENT.md, crates/runtime/docs/PRESENCE.md, crates/runtime/docs/RESIDENT.md, crates/livecell/docs/LIVECELL.md, crates/livecell/docs/FLY.md, docs/reference/ERRORS.md, crates/plugins/docs/HTTP-CLIENT.md, crates/plugins/docs/OTP.md, crates/plugins/docs/OBJECT-STORE.md, crates/plugins/docs/SEAORM.md, crates/plugins/docs/SESSION.md",
        ]
    );
}

/// 改名后留在 FLY.md 的旧 `fly_` 码被拦下；表名这类生产标识符照常放行。
#[test]
fn a_renamed_fly_code_left_in_the_fly_contract_fails() {
    let produced = set(&["fly_admin_unsupported"]);
    let fly = "`fly_admin_unsupported` 与 `fly_users`\n\n`fly_admin_unavailable`\n".to_owned();
    let documents = [("plugins/livecell/fly/docs/FLY.md", fly)];
    assert_eq!(
        codes::check(&produced, &documents, &set(&["fly_users"])),
        vec!["plugins/livecell/fly/docs/FLY.md:3: `fly_admin_unavailable` is not an error code or identifier in the production sources"]
    );
}

fn yaml(source: &str) -> serde_norway::Value {
    serde_norway::from_str(source).unwrap()
}

const RULES: &str = "groups:\n  - name: kxed\n    rules:\n      - alert: KxedDown\n        expr: up == 0\n      - alert: KxedLatencyHigh\n        expr: x > 1\n";
const TEST: &str = "rule_files:\n  - prometheus-rules.yaml\ntests:\n  - interval: 1m\n    alert_rule_test:\n      - alertname: KxedDown\n        eval_time: 1m\n      - alertname: KxedLatencyHigh\n        eval_time: 1m\n";
const README: &str = "# 告警\n\n| 文件 | 告警数 | 覆盖 |\n|---|---|---|\n| [`prometheus-rules.yaml`](prometheus-rules.yaml) | 两条 | 宕机与变慢 |\n";

#[test]
fn alert_counts_and_tests_that_match_pass() {
    let rules = BTreeMap::from([(
        "prometheus-rules.yaml".to_owned(),
        alerts::alert_names(&yaml(RULES)),
    )]);
    let tests = BTreeMap::from([("prometheus-rules.test.yaml".to_owned(), yaml(TEST))]);
    assert_eq!(
        alerts::compare(README, &rules, &tests),
        Vec::<String>::new()
    );
    for (text, value) in [
        ("2", 2),
        ("14 条", 14),
        ("十条", 10),
        ("十一条", 11),
        ("二十三条持续限载", 23),
        ("三十二条", 32),
        ("九", 9),
    ] {
        assert_eq!(alerts::number(text), Some(value), "{text}");
    }
    assert_eq!(alerts::number("若干"), None);
}

#[test]
fn a_wrong_count_an_untested_alert_or_an_unlisted_file_fails() {
    let rules = BTreeMap::from([
        (
            "prometheus-rules.yaml".to_owned(),
            alerts::alert_names(&yaml(RULES)),
        ),
        (
            "prometheus-extra.yaml".to_owned(),
            vec!["KxedExtra".to_owned()],
        ),
    ]);
    let other = TEST.replace("prometheus-rules.yaml", "prometheus-extra.yaml");
    let tests = BTreeMap::from([
        (
            "prometheus-rules.test.yaml".to_owned(),
            yaml(&TEST.replace("alertname: KxedLatencyHigh", "alertname: KxedDown")),
        ),
        ("prometheus-extra.test.yaml".to_owned(), yaml(&other)),
    ]);
    let found = alerts::compare(&README.replace("两条", "三条"), &rules, &tests);
    assert_eq!(
        found,
        vec![
            "deploy/observability/README.md has no 告警数 row for prometheus-extra.yaml",
            "deploy/observability/prometheus-extra.yaml: alert KxedExtra has no alertname case in a *.test.yaml that loads prometheus-extra.yaml",
            "deploy/observability/README.md:5: prometheus-rules.yaml has 2 alerts but the table says 3",
            "deploy/observability/prometheus-rules.yaml: alert KxedLatencyHigh has no alertname case in a *.test.yaml that loads prometheus-rules.yaml",
        ]
    );
}

#[test]
fn the_repository_check_reads_the_observability_directory() {
    let directory = tempfile::tempdir().unwrap();
    let files = [
        ("deploy/observability/README.md", README),
        ("deploy/observability/prometheus-rules.yaml", RULES),
        ("deploy/observability/prometheus-rules.test.yaml", TEST),
    ];
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.iter().map(|(path, _)| (*path).to_owned()));
    assert_eq!(
        check(directory.path(), &tracked, &BTreeSet::new()).unwrap(),
        Vec::<String>::new()
    );
    let broken = Tracked::new(files[..2].iter().map(|(path, _)| (*path).to_owned()));
    assert_eq!(
        check(directory.path(), &broken, &BTreeSet::new())
            .unwrap()
            .len(),
        2
    );
}
