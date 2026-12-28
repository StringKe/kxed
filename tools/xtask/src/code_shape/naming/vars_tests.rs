use super::vars::env_failures;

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
            format!(
                "deploy/x.sh:1: `{REORDERED}` puts the domain before TEST; write `KXED_TEST_SEAORM_DATABASE_URL`"
            ),
            format!(
                "deploy/x.sh:1: `{BENCH_FIRST}` puts the domain before BENCH; write `KXED_BENCH_TASK_NODES`"
            ),
            format!(
                "deploy/x.sh:1: `{MILLIS}` ends with _MILLIS; integer durations end with _MS or _SECS"
            ),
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
            format!(
                "benchmark/aws/env.sh:1: `{SECONDS}` ends with _SECONDS; integer durations end with _MS or _SECS"
            ),
            format!(
                "benchmark/aws/env.sh:1: `{SURFACES}` is a benchmark variable; name it `KXED_BENCH_<tool or domain>_*`"
            ),
            format!(
                "benchmark/aws/env.sh:1: `{AWS}` is a benchmark variable; name it `KXED_BENCH_<tool or domain>_*`"
            ),
        ]
    );
    assert_eq!(
        env_failures("deploy/x.sh", &[line.as_str()]),
        [format!(
            "deploy/x.sh:1: `{SECONDS}` ends with _SECONDS; integer durations end with _MS or _SECS"
        )]
    );
}

#[test]
fn variables_read_by_tests_and_child_handoffs_lead_with_test() {
    let good = [
        "const CHILD: &str = \"KXED_TEST_AUTH_CHILD_TOKEN\";",
        "    .env(\"KXED_ENV\", \"production\")",
        "    assert_eq!(cookie_locale(\"KXED_LOCALE=zh-CN\"), None);",
    ];
    assert!(env_failures("crates/plugins/src/auth/tests/sql.rs", &good).is_empty());
    let bad = [
        "const CHILD: &str = \"KXED_AUTH_CHILD_TOKEN\";",
        "    let namespace = std::env::var(\"KXED_REDIS_WORKER_NAMESPACE\");",
    ];
    assert!(env_failures("crates/plugins/src/auth/sql.rs", &bad).is_empty());
    assert!(env_failures("tools/xtask/src/docs_check/tests/naming.rs", &bad).is_empty());
    assert_eq!(
        env_failures("crates/runtime/tests/task_storage_redis/process.rs", &bad),
        [
            "crates/runtime/tests/task_storage_redis/process.rs:1: `KXED_AUTH_CHILD_TOKEN` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`",
            "crates/runtime/tests/task_storage_redis/process.rs:2: `KXED_REDIS_WORKER_NAMESPACE` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`",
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
        [
            "tests/deploy/dry-run.sh:4: `KXED_SCHEMA_CONTEXT` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`"
        ]
    );
    assert!(env_failures("deploy/compose/smoke.sh", &script).is_empty());
    let suite = [
        "const url = process.env.KXED_TEST_BROWSER_BASE_URL",
        "const executablePath = process.env.KXED_BROWSER_CHROME",
        "const url = process.env.KXED_BROWSER_BASE_URL",
    ];
    assert_eq!(
        env_failures("crates/livecell/web/tests/e2e/support.mjs", &suite),
        [
            "crates/livecell/web/tests/e2e/support.mjs:3: `KXED_BROWSER_BASE_URL` is a test variable; name it `KXED_TEST_<domain>_*`, and a child-process handoff `KXED_TEST_<domain>_CHILD_*`"
        ]
    );
}

const SITE: &str = concat!("KXED_SITE", "_ADDRESS");

/// systemd 环境文件与 Caddyfile 里的单下划线变量只能是 NAMING 第 5 节的几类，代理自己的值不带 `KXED_` 前缀。
#[test]
fn environment_files_and_caddyfiles_hold_only_listed_single_underscore_variables() {
    let preset = [
        "KXED_ENV=production",
        "KXED_CONFIG_DIR=/etc/kxed/config",
        "KXED__FABRIC__SEEDS=10.0.0.1:7946",
        "KXED_SERVICES_REGISTRY=docker.io",
        "CADDY_SITE_ADDRESS=http://localhost",
    ];
    assert!(env_failures("deploy/ec2/kxed-caddy.env", &preset).is_empty());
    let site = format!("{SITE}=http://localhost");
    let block = format!("{{${SITE}:http://localhost}} {{");
    let reason = "is not a bootstrap, build, test, tool or host variable; name a proxy or shell value without the `KXED_` prefix and set config keys as `KXED__<NS>__<PATH>`";
    assert_eq!(
        env_failures("deploy/ec2/caddy/caddy.env", &[site.as_str()]),
        [format!("deploy/ec2/caddy/caddy.env:1: `{SITE}` {reason}")]
    );
    assert_eq!(
        env_failures("deploy/ec2/caddy/Caddyfile", &[block.as_str()]),
        [format!("deploy/ec2/caddy/Caddyfile:1: `{SITE}` {reason}")]
    );
    assert!(env_failures("deploy/ec2/caddy/kxed.conf", &[site.as_str()]).is_empty());
}
