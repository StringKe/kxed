use super::vars::{env_failures, span_failures, xtask_command_failures, XTASK_MAIN};

// 反例变量名拆成两段写，这个文件本身才不会被同一条规则拦下。
const REORDERED: &str = concat!("KXED_SEAORM", "_TEST_DATABASE_URL");
const BENCH_FIRST: &str = concat!("KXED_TASK", "_BENCH_NODES");
const MILLIS: &str = concat!("KXED_TEST_TASK_SHUTDOWN", "_MILLIS");

#[test]
fn variables_lead_with_test_or_bench_before_the_domain() {
    let good = "export KXED_TEST_SEAORM_DATABASE_URL=x KXED_BENCH_TASK_NODES=1 KXED__APP__KEY=k MY_KXED_SEAORM_TEST_X=1 KXED_TEST_TASK_SHUTDOWN_MS=5";
    assert!(env_failures("tools/xtask/src/services/variables.rs", &[good]).is_empty());
    let line = format!("{REORDERED} {BENCH_FIRST} {MILLIS}");
    assert_eq!(
        env_failures("deploy/x.sh", &[line.as_str()]),
        [
            format!("deploy/x.sh:1: `{REORDERED}` puts the domain before TEST; write `KXED_TEST_SEAORM_DATABASE_URL`"),
            format!("deploy/x.sh:1: `{BENCH_FIRST}` puts the domain before BENCH; write `KXED_BENCH_TASK_NODES`"),
            format!("deploy/x.sh:1: `{MILLIS}` ends with _MILLIS; integer durations end with _MS or _SECS"),
        ]
    );
    let registry = "tools/xtask/src/docs_check/renames/variables.rs";
    assert!(env_failures(registry, &[line.as_str()]).is_empty());
}

const SECONDS: &str = concat!("KXED_TEST_TASK_WAIT", "_SECONDS");
const SURFACES: &str = concat!("KXED_SUR", "FACES_JOB");
const AWS: &str = concat!("KXED_A", "WS_LOG_DIR");

#[test]
fn integer_durations_use_secs_or_ms_and_benchmark_variables_lead_with_bench() {
    let good = "KXED_TEST_TASK_WAIT_SECS=1 KXED_BENCH_SURFACES_JOB=x KXED_BENCH_AWS_IDLE_SECS=5 KXED_TEST_X_MS=1 KXED_BROWSER_CHROME=/c KXED_ENV=production KXED__FABRIC__PSK=k";
    assert!(env_failures("benchmark/src/bin/surfaces/worker.rs", &[good]).is_empty());
    let line = format!("{SECONDS} {SURFACES} {AWS}");
    assert_eq!(
        env_failures("benchmark/aws/env.sh", &[line.as_str()]),
        [
            format!("benchmark/aws/env.sh:1: `{SECONDS}` ends with _SECONDS; integer durations end with _MS or _SECS"),
            format!("benchmark/aws/env.sh:1: `{SURFACES}` is a benchmark variable; name it `KXED_BENCH_<tool or domain>_*`"),
            format!("benchmark/aws/env.sh:1: `{AWS}` is a benchmark variable; name it `KXED_BENCH_<tool or domain>_*`"),
        ]
    );
    assert_eq!(
        env_failures("deploy/x.sh", &[line.as_str()]),
        [format!("deploy/x.sh:1: `{SECONDS}` ends with _SECONDS; integer durations end with _MS or _SECS")]
    );
}

#[test]
fn variables_read_by_tests_and_child_handoffs_lead_with_test() {
    let good = [
        "const CHILD: &str = \"KXED_TEST_AUTH_CHILD_TOKEN\";",
        "    .env(\"KXED_ENV\", \"production\")",
        "    assert_eq!(cookie_locale(\"KXED_LOCALE=zh-CN\"), None);",
    ];
    assert!(env_failures("plugins/auth/src/tests/sql.rs", &good).is_empty());
    let bad = [
        "const CHILD: &str = \"KXED_AUTH_CHILD_TOKEN\";",
        "    let namespace = std::env::var(\"KXED_REDIS_WORKER_NAMESPACE\");",
    ];
    assert!(env_failures("plugins/auth/src/sql.rs", &bad).is_empty());
    assert!(env_failures("tools/xtask/src/docs_check/tests/naming.rs", &bad).is_empty());
    assert_eq!(
        env_failures("capabilities/task/tests/storage_redis/process.rs", &bad),
        [
            "capabilities/task/tests/storage_redis/process.rs:1: `KXED_AUTH_CHILD_TOKEN` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`",
            "capabilities/task/tests/storage_redis/process.rs:2: `KXED_REDIS_WORKER_NAMESPACE` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`",
        ]
    );
}

/// shell 脚本里的每个名字都是变量，浏览器端到端用例经 `process.env.` 读；仓库工具变量、引导变量与宿主专属项照常放行。
#[test]
fn shell_scripts_and_browser_suites_read_only_test_tool_or_host_variables() {
    let script = [
        "context=\"${KXED_TEST_DEPLOY_SCHEMA_CONTEXT:-}\"",
        "docker=\"${KXED_DEPLOY_DOCKER:-docker}\" KXED_ENV=production",
        "rg -c 'image: \\$\\{KXED_IMAGE' \"$manifest\"",
        "context=\"${KXED_SCHEMA_CONTEXT:-}\"",
    ];
    assert_eq!(
        env_failures("tests/deploy/dry-run.sh", &script),
        ["tests/deploy/dry-run.sh:4: `KXED_SCHEMA_CONTEXT` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`"]
    );
    assert!(env_failures("deploy/compose/smoke.sh", &script).is_empty());
    let suite = [
        "const url = process.env.KXED_TEST_BROWSER_BASE_URL",
        "const executablePath = process.env.KXED_BROWSER_CHROME",
        "const url = process.env.KXED_BROWSER_BASE_URL",
    ];
    assert_eq!(
        env_failures("plugins/livecell/engine/e2e/support.mjs", &suite),
        ["plugins/livecell/engine/e2e/support.mjs:3: `KXED_BROWSER_BASE_URL` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`"]
    );
}

#[test]
fn span_names_are_dotted_domain_actions() {
    let good = [
        "let span = tracing::info_span!(\"http.request\", method = %m);",
        "let attempt = tracing::info_span!(",
        "    parent: &run,",
        "    \"task.attempt\",",
        "let s = tracing::span!(target: \"kxed::task\", Level::INFO, \"task.run\");",
        "// info_span!(\"legacy\")",
        ".and_then(|parent| kxed_core::trace::instrument(parent, \"event.handle\"))",
    ];
    assert!(span_failures("capabilities/x/src/trace.rs", &good).is_empty());
    let bad = [
        "let span = info_span!(\"http_request\");",
        "let span = debug_span!(\"connection\");",
        ".and_then(|parent| kxed_core::trace::instrument(&parent, \"remote\"))",
    ];
    assert_eq!(
        span_failures("crates/x/src/trace.rs", &bad),
        [
            "crates/x/src/trace.rs:1: span `http_request` is not a dotted lowercase `<domain>.<action>` name",
            "crates/x/src/trace.rs:2: span `connection` is not a dotted lowercase `<domain>.<action>` name",
            "crates/x/src/trace.rs:3: span `remote` is not a dotted lowercase `<domain>.<action>` name",
        ]
    );
}

#[test]
fn xtask_commands_start_with_their_module_and_call_run() {
    let main = [
        "        \"code-shape\" => code_shape::run(args),",
        "        \"compose-contract\" => no_arguments(&command, args, compose::run),",
        "        \"kustomize-prepare\" => kustomize::prepare::run(&one_argument(&command, args)?),",
        "        \"release\" => gate::release(args),",
        "        \"help\" | \"--help\" | \"-h\" => {",
        "        \"default-process-smoke\" => no_arguments(&command, args, default_smoke::run),",
        "        \"protocol-smoke\" => protocol::run_cli(args),",
    ];
    assert_eq!(
        xtask_command_failures(XTASK_MAIN, &main),
        [
            "tools/xtask/src/main.rs:6: `default-process-smoke` dispatches to `default_smoke::run`; name the command after its module `default-smoke` and call the module's `run`",
            "tools/xtask/src/main.rs:7: `protocol-smoke` dispatches to `protocol::run_cli`; name the command after its module `protocol` and call the module's `run`",
        ]
    );
}
