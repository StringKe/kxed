mod affected;
mod commands;
mod floor;
mod images;
mod lifecycle;
mod rounds;
mod variables;

use crate::support;
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::fs;
use variables::{Secrets, variables};

pub(crate) use commands::documented as documented_commands;
pub(crate) use rounds::{IMAGE_BUILD, Target, run_recorded};

const USAGE: &str = "services env [--sql pg|mysql|tidb] [--kv redis|valkey] [--s3 rustfs] [--bench pg|mysql|redis|valkey]";
const NETFILTER_IMAGE: &str = "kxed-test-netfilter:local";
const FAKETIME_IMAGE: &str = "kxed-test-valkey-faketime:local";
const REDIS_FAKETIME_IMAGE: &str = "kxed-test-redis-faketime:local";
const PG_FAKETIME_IMAGE: &str = "kxed-test-postgres-faketime:local";
const MYSQL_FAKETIME_IMAGE: &str = "kxed-test-mysql-faketime:local";
const TIDB_FAKETIME_IMAGE: &str = "kxed-test-tidb-faketime:local";
/// `compose.yaml` 的 `search` profile，search-engines 轮次连接全部五个引擎。
pub(crate) const SEARCH_ENGINES: [&str; 5] = [
    "meili",
    "typesense",
    "clickhouse",
    "elasticsearch",
    "opensearch",
];

pub(crate) fn run(args: Vec<String>) -> Result<()> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("env") => env(args),
        Some("rounds") => rounds::run(args.collect()),
        Some("floor") => floor::run(args.collect()),
        _ => bail!(
            "usage: cargo xtask {USAGE}\n       cargo xtask {}\n       cargo xtask {}",
            rounds::USAGE,
            floor::USAGE
        ),
    }
}

fn env(args: impl Iterator<Item = String>) -> Result<()> {
    let round = Round::parse(args)?;
    let secrets = load_secrets()?;
    secrets.require(&round)?;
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
pub(crate) enum Sql {
    Pg,
    Mysql,
    Tidb,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kv {
    Redis,
    Valkey,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum S3 {
    Rustfs,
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
    s3: Option<S3>,
    bench: Option<Bench>,
}

impl Round {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut values = BTreeMap::new();
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            if !matches!(flag.as_str(), "--sql" | "--kv" | "--s3" | "--bench") {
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
        let s3 = values
            .get("--s3")
            .map(|value| S3::parse(value))
            .transpose()?;
        let bench = match values.get("--bench").map(String::as_str) {
            None => None,
            Some("pg") => Some(Bench::Pg),
            Some("mysql") => Some(Bench::Mysql),
            Some("redis") => Some(Bench::Redis),
            Some("valkey") => Some(Bench::Valkey),
            Some(other) => bail!("--bench accepts pg, mysql, redis or valkey, not {other}"),
        };
        Ok(Self { sql, kv, s3, bench })
    }
}

impl Sql {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "pg" => Ok(Self::Pg),
            "mysql" => Ok(Self::Mysql),
            "tidb" => Ok(Self::Tidb),
            other => bail!("--sql accepts pg, mysql or tidb, not {other}"),
        }
    }
}

impl Kv {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "redis" => Ok(Self::Redis),
            "valkey" => Ok(Self::Valkey),
            other => bail!("--kv accepts redis or valkey, not {other}"),
        }
    }
}

impl S3 {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "rustfs" => Ok(Self::Rustfs),
            other => bail!("--s3 accepts rustfs, not {other}"),
        }
    }
}

#[cfg(test)]
mod tests;
