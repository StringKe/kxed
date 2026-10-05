mod commands;
mod rounds;

use crate::support;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;

const USAGE: &str =
    "services env [--sql pg|mysql|tidb] [--kv redis|valkey] [--bench pg|mysql|redis|valkey]";
const NETFILTER_IMAGE: &str = "kxed-test-netfilter:local";
const FAKETIME_IMAGE: &str = "kxed-test-valkey-faketime:local";

pub(crate) fn run(args: Vec<String>) -> Result<()> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("env") => env(args),
        Some("rounds") => rounds::run(args.collect()),
        _ => bail!(
            "usage: cargo xtask {USAGE}\n       cargo xtask {}",
            rounds::USAGE
        ),
    }
}

fn env(args: impl Iterator<Item = String>) -> Result<()> {
    let round = Round::parse(args)?;
    let secrets = load_secrets()?;
    for (key, value) in variables(&round, &secrets) {
        println!("export {key}='{value}'");
    }
    Ok(())
}

fn load_secrets() -> Result<Secrets> {
    let path = support::workspace_root().join(".env");
    let content = fs::read_to_string(&path).with_context(|| {
        format!(
            "cannot read {}; copy .env.example to .env and fill it",
            path.display()
        )
    })?;
    Secrets::parse(&content)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sql {
    Pg,
    Mysql,
    Tidb,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kv {
    Redis,
    Valkey,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bench {
    Pg,
    Mysql,
    Redis,
    Valkey,
}

#[derive(Debug, PartialEq)]
struct Round {
    sql: Sql,
    kv: Kv,
    bench: Option<Bench>,
}

impl Round {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut values = BTreeMap::new();
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            if !matches!(flag.as_str(), "--sql" | "--kv" | "--bench") {
                bail!("unknown option {flag}; usage: cargo xtask {USAGE}");
            }
            let Some(value) = args.next() else {
                bail!("{flag} requires a value");
            };
            if values.insert(flag.clone(), value).is_some() {
                bail!("{flag} given more than once");
            }
        }
        let sql = match values.get("--sql") {
            None => Sql::Pg,
            Some(value) => Sql::parse(value)?,
        };
        let kv = match values.get("--kv") {
            None => Kv::Redis,
            Some(value) => Kv::parse(value)?,
        };
        let bench = match values.get("--bench").map(String::as_str) {
            None => None,
            Some("pg") => Some(Bench::Pg),
            Some("mysql") => Some(Bench::Mysql),
            Some("redis") => Some(Bench::Redis),
            Some("valkey") => Some(Bench::Valkey),
            Some(other) => bail!("--bench accepts pg, mysql, redis or valkey, not {other}"),
        };
        Ok(Self { sql, kv, bench })
    }
}

struct Secrets {
    pg: String,
    mysql: String,
    redis: String,
    meili: String,
    typesense: String,
    clickhouse: String,
}

impl Secrets {
    fn parse(content: &str) -> Result<Self> {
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
                bail!("{key} in .env must be non-empty and use only [A-Za-z0-9._~-]; generate it with `openssl rand -hex 24`");
            }
            Ok(value.to_owned())
        };
        Ok(Self {
            pg: take("KXED_SERVICES_PG_PASSWORD")?,
            mysql: take("KXED_SERVICES_MYSQL_ROOT_PASSWORD")?,
            redis: take("KXED_SERVICES_REDIS_PASSWORD")?,
            meili: take("KXED_SERVICES_MEILI_MASTER_KEY")?,
            typesense: take("KXED_SERVICES_TYPESENSE_API_KEY")?,
            clickhouse: take("KXED_SERVICES_CLICKHOUSE_PASSWORD")?,
        })
    }
}

fn sql_url(sql: Sql, secrets: &Secrets, database: &str) -> String {
    match sql {
        Sql::Pg => format!("postgres://kxed:{}@127.0.0.1:25432/{database}", secrets.pg),
        Sql::Mysql => format!("mysql://root:{}@127.0.0.1:25306/{database}", secrets.mysql),
        Sql::Tidb => format!("mysql://root@127.0.0.1:25400/{database}"),
    }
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
            format!("redis-cluster://:{password}@127.0.0.1:25391?node=127.0.0.1:25392&node=127.0.0.1:25393"),
        ),
        ("KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX", "kxed-test-redis-cluster-".into()),
        (
            "KXED_TEST_REDIS_SENTINEL_URL",
            format!("redis-sentinel://:{password}@127.0.0.1:25384?node=127.0.0.1:25385&node=127.0.0.1:25386&sentinelServiceName=kxed&sentinelPassword={password}"),
        ),
        ("KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX", "kxed-test-redis-sentinel-".into()),
    ]
}

fn task_kv_url(kv: Kv, secrets: &Secrets) -> String {
    match kv {
        Kv::Redis => format!("redis://:{}@127.0.0.1:25380/0", secrets.redis),
        Kv::Valkey => format!("valkey://:{}@127.0.0.1:25381/0", secrets.redis),
    }
}

fn variables(round: &Round, secrets: &Secrets) -> Vec<(&'static str, String)> {
    let sql = |database: &str| sql_url(round.sql, secrets, database);
    let mut out = vec![("KXED_TEST_TASK_DATABASE_URL", sql("kxed_task_test"))];
    match round.sql {
        Sql::Pg => out.push(("KXED_TEST_TASK_DATABASE_CONTAINER", "kxed-test-pg".into())),
        Sql::Mysql => out.push((
            "KXED_TEST_TASK_DATABASE_CONTAINER",
            "kxed-test-mysql".into(),
        )),
        Sql::Tidb => {}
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
    let meili = "http://127.0.0.1:25700".to_owned();
    let typesense = "http://127.0.0.1:25108".to_owned();
    let clickhouse = format!("http://default:{}@127.0.0.1:25123", secrets.clickhouse);
    out.extend([
        ("KXED_FLY_TEST_DATABASE_URL", sql("kxed_task_test")),
        ("KXED_TEST_SEARCH_DATABASE_URL", sql("kxed_search_test")),
        ("KXED_SEAORM_TEST_DATABASE_URL", sql("kxed_seaorm_test")),
        ("KXED_SEAORM_TEST_DIALECT", dialect.into()),
        ("KXED_AUTH_TEST_DATABASE_URL", sql("kxed_auth_test")),
        (
            "KXED_TEST_PLUGIN_STACK_DATABASE_URL",
            sql("kxed_plugin_stack_test"),
        ),
        ("KXED_TEST_CACHE_REDIS_URL", kv_url.clone()),
        ("KXED_TEST_TASK_REDIS_URL", kv_url),
        ("KXED_TEST_TASK_REDIS_CONTAINER", kv_container.into()),
        ("KXED_TEST_SESSION_REDIS_URL", redis_url(secrets)),
        ("KXED_TEST_REDIS_URL", redis_url(secrets)),
    ]);
    out.extend(redis_topology(secrets));
    out.extend([
        ("KXED_TEST_NETFILTER_IMAGE", NETFILTER_IMAGE.into()),
        ("KXED_DB_OUTAGE_NETFILTER_IMAGE", NETFILTER_IMAGE.into()),
        ("KXED_TEST_VALKEY_FAKETIME_IMAGE", FAKETIME_IMAGE.into()),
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
            "KXED_SURFACES_TASK_PG_URL",
            sql_url(Sql::Pg, secrets, "kxed_bench"),
        ),
        (
            "KXED_SURFACES_TASK_MYSQL_URL",
            sql_url(Sql::Mysql, secrets, "kxed_bench"),
        ),
        (
            "KXED_SURFACES_TASK_TIDB_URL",
            sql_url(Sql::Tidb, secrets, "kxed_bench"),
        ),
        (
            "KXED_SURFACES_TASK_VALKEY_URL",
            task_kv_url(Kv::Valkey, secrets),
        ),
        ("KXED_SURFACES_REDIS_URL", redis_url(secrets)),
        ("KXED_SATURATE_REDIS_URL", redis_url(secrets)),
        (
            "KXED_SURFACES_SEARCH_PG_URL",
            sql_url(Sql::Pg, secrets, "kxed_bench"),
        ),
        ("KXED_SURFACES_SEARCH_MEILI_URL", meili),
        ("KXED_SURFACES_SEARCH_MEILI_KEY", secrets.meili.clone()),
        ("KXED_SURFACES_SEARCH_TYPESENSE_URL", typesense),
        (
            "KXED_SURFACES_SEARCH_TYPESENSE_KEY",
            secrets.typesense.clone(),
        ),
        ("KXED_SURFACES_SEARCH_CLICKHOUSE_URL", clickhouse),
    ]);
    if let Some(bench) = round.bench {
        let url = match bench {
            Bench::Pg => sql_url(Sql::Pg, secrets, "kxed_bench"),
            Bench::Mysql => sql_url(Sql::Mysql, secrets, "kxed_bench"),
            Bench::Redis => redis_url(secrets),
            Bench::Valkey => task_kv_url(Kv::Valkey, secrets),
        };
        out.push(("KXED_TASK_BENCH_DATABASE_URL", url));
    }
    out
}

#[cfg(test)]
mod tests;
