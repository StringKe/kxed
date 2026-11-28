mod affected;
mod coverage;
mod filter_names;
mod images;
mod rounds;
mod topology;

use super::*;

const ENV: &str = "# comment\nKXED_SERVICES_REGISTRY=docker.io\nKXED_SERVICES_PG_PASSWORD=pgsecret\nKXED_SERVICES_MYSQL_ROOT_PASSWORD=mysecret\nKXED_SERVICES_REDIS_PASSWORD=kvsecret\n\nKXED_SERVICES_MEILI_MASTER_KEY=meilikey\nKXED_SERVICES_TYPESENSE_API_KEY=tskey\nKXED_SERVICES_CLICKHOUSE_PASSWORD=chsecret\n";

fn round(args: &[&str]) -> Round {
    Round::parse(args.iter().map(|value| (*value).to_owned())).unwrap()
}

fn lookup(round: &Round) -> BTreeMap<&'static str, String> {
    let secrets = Secrets::parse(ENV).unwrap();
    variables(round, &secrets).into_iter().collect()
}

#[test]
fn default_round_targets_postgres_and_the_dedicated_redis() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_TASK_DATABASE_URL"],
        "postgres://kxed:pgsecret@127.0.0.1:25432/kxed_task_test"
    );
    assert_eq!(vars["KXED_TEST_TASK_DATABASE_CONTAINER"], "kxed-test-pg");
    assert_eq!(
        vars["KXED_TEST_FLY_DATABASE_URL"],
        vars["KXED_TEST_TASK_DATABASE_URL"]
    );
    assert_eq!(vars["KXED_TEST_SEAORM_DIALECT"], "Postgres");
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_URL"],
        "redis://:kvsecret@127.0.0.1:25380/0"
    );
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_CONTAINER"],
        "kxed-task-test-redis"
    );
    assert_eq!(
        vars["KXED_TEST_SESSION_REDIS_URL"],
        "redis://:kvsecret@127.0.0.1:25379/0"
    );
    assert!(!vars.contains_key("KXED_BENCH_TASK_DATABASE_URL"));
    assert_eq!(
        vars["KXED_BENCH_SATURATE_TASK_PG_URL"],
        "postgres://kxed:pgsecret@127.0.0.1:25432/kxed_bench"
    );
}

#[test]
fn mysql_and_valkey_round_uses_separate_databases_and_the_valkey_container() {
    let vars = lookup(&round(&["--sql", "mysql", "--kv", "valkey"]));
    assert_eq!(
        vars["KXED_TEST_SEARCH_DATABASE_URL"],
        "mysql://root:mysecret@127.0.0.1:25306/kxed_search_test"
    );
    assert_eq!(vars["KXED_TEST_TASK_DATABASE_CONTAINER"], "kxed-test-mysql");
    assert_eq!(vars["KXED_TEST_SEAORM_DIALECT"], "MySql");
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_URL"],
        "valkey://:kvsecret@127.0.0.1:25381/0"
    );
    assert_eq!(
        vars["KXED_TEST_TASK_REDIS_CONTAINER"],
        "kxed-task-test-valkey"
    );
}

#[test]
fn tidb_round_names_its_pausable_container() {
    let vars = lookup(&round(&["--sql", "tidb"]));
    assert_eq!(
        vars["KXED_TEST_AUTH_DATABASE_URL"],
        "mysql://root@127.0.0.1:25400/kxed_auth_test"
    );
    assert_eq!(vars["KXED_TEST_SEAORM_DIALECT"], "TiDb");
    assert_eq!(vars["KXED_TEST_TASK_DATABASE_CONTAINER"], "kxed-test-tidb");
}

#[test]
fn bench_backend_selects_the_task_bench_url() {
    let cases = [
        ("pg", "postgres://kxed:pgsecret@127.0.0.1:25432/kxed_bench"),
        ("mysql", "mysql://root:mysecret@127.0.0.1:25306/kxed_bench"),
        ("redis", "redis://:kvsecret@127.0.0.1:25379/0"),
        ("valkey", "valkey://:kvsecret@127.0.0.1:25381/0"),
    ];
    for (backend, expected) in cases {
        let vars = lookup(&round(&["--bench", backend]));
        assert_eq!(vars["KXED_BENCH_TASK_DATABASE_URL"], expected, "{backend}");
    }
}

#[test]
fn invalid_arguments_are_rejected() {
    for args in [
        &["--sql", "sqlite"][..],
        &["--kv"][..],
        &["--sql", "pg", "--sql", "mysql"][..],
        &["--cache", "redis"][..],
        &["--s3", "minio"][..],
    ] {
        assert!(Round::parse(args.iter().map(|value| (*value).to_owned())).is_err());
    }
}

#[test]
fn the_redis_plugin_round_reads_the_shared_redis() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_REDIS_URL"],
        vars["KXED_TEST_SESSION_REDIS_URL"]
    );
    let valkey = lookup(&round(&["--kv", "valkey"]));
    assert_eq!(
        valkey["KXED_TEST_REDIS_URL"],
        "valkey://:kvsecret@127.0.0.1:25381/0"
    );
    assert_eq!(
        valkey["KXED_TEST_SESSION_REDIS_URL"],
        vars["KXED_TEST_SESSION_REDIS_URL"]
    );
}

#[test]
fn topology_variables_point_at_the_published_cluster_and_sentinel_ports() {
    let vars = lookup(&round(&[]));
    assert_eq!(
        vars["KXED_TEST_REDIS_CLUSTER_URL"],
        "redis-cluster://:kvsecret@127.0.0.1:25391?node=127.0.0.1:25392&node=127.0.0.1:25393"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_SENTINEL_URL"],
        "redis-sentinel://:kvsecret@127.0.0.1:25384?node=127.0.0.1:25385&node=127.0.0.1:25386&sentinelServiceName=kxed&sentinelPassword=kvsecret"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX"],
        "kxed-test-redis-cluster-"
    );
    assert_eq!(
        vars["KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX"],
        "kxed-test-redis-sentinel-"
    );
}

#[test]
fn missing_or_unsafe_secrets_name_the_key_without_echoing_values() {
    let missing = ENV.replace("KXED_SERVICES_REDIS_PASSWORD=kvsecret\n", "");
    let error = Secrets::parse(&missing).err().unwrap().to_string();
    assert!(error.contains("KXED_SERVICES_REDIS_PASSWORD"), "{error}");
    assert!(!error.contains("pgsecret"), "{error}");
    let unsafe_value = ENV.replace("pgsecret", "pg'secret value");
    let error = Secrets::parse(&unsafe_value).err().unwrap().to_string();
    assert!(error.contains("KXED_SERVICES_PG_PASSWORD"), "{error}");
    assert!(!error.contains("secret value"), "{error}");
}
