use super::{Bench, Kv, Round, S3, Sql};
use super::{
    FAKETIME_IMAGE, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE, REDIS_FAKETIME_IMAGE,
    TIDB_FAKETIME_IMAGE,
};
use anyhow::{Result, bail};
use std::collections::BTreeMap;

const S3_SECRET_KEY: &str = "KXED_SERVICES_S3_SECRET_KEY";

pub(super) struct Secrets {
    pg: String,
    mysql: String,
    redis: String,
    meili: String,
    typesense: String,
    clickhouse: String,
    /// 只有 storage 轮次用到，没有它的 `.env` 照常服务其余轮次。
    s3: Option<String>,
}

impl Secrets {
    pub(super) fn parse(content: &str) -> Result<Self> {
        let mut entries = BTreeMap::new();
        for line in content.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                entries.insert(key.trim().to_owned(), value.trim().to_owned());
            }
        }
        let take = |key: &str| -> Result<String> {
            let value = entries.get(key).map(String::as_str).unwrap_or_default();
            // 值会进 URL userinfo 与单引号 shell 字面量，只放行两边都不需要转义的字符。
            let safe = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte);
            if value.is_empty() || !value.bytes().all(safe) {
                bail!(
                    "{key} in .env must be non-empty and use only [A-Za-z0-9._~-]; generate it with `openssl rand -hex 24`"
                );
            }
            Ok(value.to_owned())
        };
        let s3 = match entries.get(S3_SECRET_KEY).filter(|value| !value.is_empty()) {
            Some(_) => Some(take(S3_SECRET_KEY)?),
            None => None,
        };
        Ok(Self {
            pg: take("KXED_SERVICES_PG_PASSWORD")?,
            mysql: take("KXED_SERVICES_MYSQL_ROOT_PASSWORD")?,
            redis: take("KXED_SERVICES_REDIS_PASSWORD")?,
            meili: take("KXED_SERVICES_MEILI_MASTER_KEY")?,
            typesense: take("KXED_SERVICES_TYPESENSE_API_KEY")?,
            clickhouse: take("KXED_SERVICES_CLICKHOUSE_PASSWORD")?,
            s3,
        })
    }

    pub(super) fn require(&self, round: &Round) -> Result<()> {
        match round.s3 {
            Some(_) => self.require_s3(),
            None => Ok(()),
        }
    }

    pub(super) fn require_s3(&self) -> Result<()> {
        if self.s3.is_none() {
            bail!("--s3 needs {S3_SECRET_KEY} in .env; generate it with `openssl rand -hex 24`");
        }
        Ok(())
    }
}

fn sql_url(sql: Sql, secrets: &Secrets, database: &str) -> String {
    match sql {
        Sql::Pg => format!("postgres://kxed:{}@127.0.0.1:25432/{database}", secrets.pg),
        Sql::Mysql => format!("mysql://root:{}@127.0.0.1:25306/{database}", secrets.mysql),
        Sql::Tidb => format!("mysql://root@127.0.0.1:25400/{database}"),
    }
}

/// 与 `compose.yaml` 的 `replica` profile 对应：主库 25433，流复制副本 25434。
fn replica_pair(secrets: &Secrets, port: u16) -> String {
    format!(
        "postgres://kxed:{}@127.0.0.1:{port}/kxed_replica_test",
        secrets.pg
    )
}

/// 与 `compose.tools.yaml` 的 `pg-clusters` profile 对应：两台独立集群上的同名库。
fn pg_cluster(secrets: &Secrets, port: u16) -> String {
    format!(
        "postgres://kxed:{}@127.0.0.1:{port}/kxed_cross_cluster",
        secrets.pg
    )
}

fn redis_url(secrets: &Secrets) -> String {
    format!("redis://:{}@127.0.0.1:25379/0", secrets.redis)
}

/// 与 `compose.yaml` 的 `redis-cluster`、`redis-sentinel` profile 对应；容器名是前缀加节点端口。
fn redis_topology(secrets: &Secrets) -> [(&'static str, String); 4] {
    let password = &secrets.redis;
    [
        (
            "KXED_TEST_REDIS_CLUSTER_URL",
            format!(
                "redis-cluster://:{password}@127.0.0.1:25391?node=127.0.0.1:25392&node=127.0.0.1:25393"
            ),
        ),
        (
            "KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX",
            "kxed-test-redis-cluster-".into(),
        ),
        (
            "KXED_TEST_REDIS_SENTINEL_URL",
            format!(
                "redis-sentinel://:{password}@127.0.0.1:25384?node=127.0.0.1:25385&node=127.0.0.1:25386&sentinelServiceName=kxed&sentinelPassword={password}"
            ),
        ),
        (
            "KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX",
            "kxed-test-redis-sentinel-".into(),
        ),
    ]
}

fn task_kv_url(kv: Kv, secrets: &Secrets) -> String {
    match kv {
        Kv::Redis => format!("redis://:{}@127.0.0.1:25380/0", secrets.redis),
        Kv::Valkey => format!("valkey://:{}@127.0.0.1:25381/0", secrets.redis),
    }
}

/// 与 `compose.yaml` 的 `storage` profile 对应，bucket 由 `rustfs-init` 创建。
fn s3(secret: &str) -> [(&'static str, String); 4] {
    [
        ("KXED_TEST_S3_ENDPOINT", "http://127.0.0.1:25900".into()),
        ("KXED_TEST_S3_BUCKET", "kxed-test".into()),
        ("KXED_TEST_S3_ACCESS_KEY_ID", "kxed-test".into()),
        ("KXED_TEST_S3_SECRET_ACCESS_KEY", secret.into()),
    ]
}

pub(super) fn variables(round: &Round, secrets: &Secrets) -> Vec<(&'static str, String)> {
    let sql = |database: &str| sql_url(round.sql, secrets, database);
    let mut out = vec![("KXED_TEST_TASK_DATABASE_URL", sql("kxed_task_test"))];
    match round.sql {
        Sql::Pg => out.push(("KXED_TEST_TASK_DATABASE_CONTAINER", "kxed-test-pg".into())),
        Sql::Mysql => out.push((
            "KXED_TEST_TASK_DATABASE_CONTAINER",
            "kxed-test-mysql".into(),
        )),
        Sql::Tidb => out.push(("KXED_TEST_TASK_DATABASE_CONTAINER", "kxed-test-tidb".into())),
    }
    let dialect = match round.sql {
        Sql::Pg => "Postgres",
        Sql::Mysql => "MySql",
        Sql::Tidb => "TiDb",
    };
    let (kv_container, kv_url) = match round.kv {
        Kv::Redis => ("kxed-task-test-redis", task_kv_url(Kv::Redis, secrets)),
        Kv::Valkey => ("kxed-task-test-valkey", task_kv_url(Kv::Valkey, secrets)),
    };
    // compose 的共享 `redis` 只有 Redis 一种，Valkey 轮次改连 task-valkey。
    let plugin_redis = match round.kv {
        Kv::Redis => redis_url(secrets),
        Kv::Valkey => kv_url.clone(),
    };
    let meili = "http://127.0.0.1:25700".to_owned();
    let typesense = "http://127.0.0.1:25108".to_owned();
    let clickhouse = format!("http://default:{}@127.0.0.1:25123", secrets.clickhouse);
    // session 的 SQL store 只写自己的 `kxed_session_records` 表，与 Fly 一样共用 Task 测试库。
    out.extend([
        ("KXED_TEST_FLY_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_SESSION_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_SEARCH_DATABASE_URL", sql("kxed_search_test")),
        ("KXED_TEST_NOTIFY_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_FEATURES_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_SETTINGS_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_SEAORM_DATABASE_URL", sql("kxed_seaorm_test")),
        ("KXED_TEST_SEAORM_DIALECT", dialect.into()),
        (
            "KXED_TEST_SEAORM_PRIMARY_URL",
            replica_pair(secrets, 25_433),
        ),
        (
            "KXED_TEST_SEAORM_REPLICA_URL",
            replica_pair(secrets, 25_434),
        ),
        ("KXED_TEST_PG_CLUSTER_A_URL", pg_cluster(secrets, 25_435)),
        ("KXED_TEST_PG_CLUSTER_B_URL", pg_cluster(secrets, 25_436)),
        ("KXED_TEST_AUTH_DATABASE_URL", sql("kxed_auth_test")),
        (
            "KXED_TEST_PLUGIN_STACK_DATABASE_URL",
            sql("kxed_plugin_stack_test"),
        ),
        ("KXED_TEST_CACHE_REDIS_URL", kv_url.clone()),
        ("KXED_TEST_TASK_REDIS_URL", kv_url),
        ("KXED_TEST_TASK_REDIS_CONTAINER", kv_container.into()),
        ("KXED_TEST_SESSION_REDIS_URL", redis_url(secrets)),
        ("KXED_TEST_REDIS_URL", plugin_redis),
    ]);
    out.extend(redis_topology(secrets));
    out.extend([
        ("KXED_TEST_NETFILTER_IMAGE", NETFILTER_IMAGE.into()),
        ("KXED_DB_OUTAGE_NETFILTER_IMAGE", NETFILTER_IMAGE.into()),
        ("KXED_TEST_VALKEY_FAKETIME_IMAGE", FAKETIME_IMAGE.into()),
        (
            "KXED_TEST_REDIS_FAKETIME_IMAGE",
            REDIS_FAKETIME_IMAGE.into(),
        ),
        ("KXED_TEST_PG_FAKETIME_IMAGE", PG_FAKETIME_IMAGE.into()),
        (
            "KXED_TEST_MYSQL_FAKETIME_IMAGE",
            MYSQL_FAKETIME_IMAGE.into(),
        ),
        ("KXED_TEST_TIDB_FAKETIME_IMAGE", TIDB_FAKETIME_IMAGE.into()),
        (
            "KXED_TEST_SEARCH_ELASTICSEARCH_URL",
            "http://127.0.0.1:25920".into(),
        ),
        (
            "KXED_TEST_SEARCH_OPENSEARCH_URL",
            "http://127.0.0.1:25921".into(),
        ),
        ("KXED_TEST_SEARCH_CLICKHOUSE_URL", clickhouse.clone()),
        ("KXED_TEST_SEARCH_MEILISEARCH_URL", meili.clone()),
        ("KXED_TEST_SEARCH_MEILISEARCH_KEY", secrets.meili.clone()),
        ("KXED_TEST_SEARCH_TYPESENSE_URL", typesense.clone()),
        ("KXED_TEST_SEARCH_TYPESENSE_KEY", secrets.typesense.clone()),
        (
            "KXED_BENCH_SURFACES_TASK_PG_URL",
            sql_url(Sql::Pg, secrets, "kxed_bench"),
        ),
        (
            "KXED_BENCH_SURFACES_TASK_MYSQL_URL",
            sql_url(Sql::Mysql, secrets, "kxed_bench"),
        ),
        (
            "KXED_BENCH_SURFACES_TASK_TIDB_URL",
            sql_url(Sql::Tidb, secrets, "kxed_bench"),
        ),
        (
            "KXED_BENCH_SURFACES_TASK_VALKEY_URL",
            task_kv_url(Kv::Valkey, secrets),
        ),
        ("KXED_BENCH_SURFACES_REDIS_URL", redis_url(secrets)),
        ("KXED_BENCH_SATURATE_REDIS_URL", redis_url(secrets)),
        (
            "KXED_BENCH_SATURATE_TASK_PG_URL",
            sql_url(Sql::Pg, secrets, "kxed_bench"),
        ),
        (
            "KXED_BENCH_SURFACES_SEARCH_PG_URL",
            sql_url(Sql::Pg, secrets, "kxed_bench"),
        ),
        ("KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL", meili),
        (
            "KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_KEY",
            secrets.meili.clone(),
        ),
        ("KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL", typesense),
        (
            "KXED_BENCH_SURFACES_SEARCH_TYPESENSE_KEY",
            secrets.typesense.clone(),
        ),
        ("KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL", clickhouse),
    ]);
    if let (Some(S3::Rustfs), Some(secret)) = (round.s3, &secrets.s3) {
        out.extend(s3(secret));
    }
    if let Some(bench) = round.bench {
        let url = match bench {
            Bench::Pg => sql_url(Sql::Pg, secrets, "kxed_bench"),
            Bench::Mysql => sql_url(Sql::Mysql, secrets, "kxed_bench"),
            Bench::Redis => redis_url(secrets),
            Bench::Valkey => task_kv_url(Kv::Valkey, secrets),
        };
        out.push(("KXED_BENCH_TASK_DATABASE_URL", url));
    }
    out
}
