use super::super::rounds::Target;
use super::super::{Kv, Sql};
use anyhow::{Result, bail};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::services) enum Backend {
    Pg,
    Mysql,
    Tidb,
    Redis,
    Valkey,
    Meili,
    Typesense,
    Clickhouse,
    Elasticsearch,
    Opensearch,
}

pub(in crate::services) struct Spec {
    pub(in crate::services) target: Target,
    /// compose.yaml 里镜像 tag 的变量名，floor 用它把 `--version` 交给 compose。
    pub(in crate::services) tag_variable: &'static str,
    pub(in crate::services) profile: &'static str,
    pub(in crate::services) services: &'static [&'static str],
    /// 共享服务的宿主端口、floor 专用的宿主端口与容器内端口。
    pub(in crate::services) ports: (u16, u16, u16),
    pub(in crate::services) rounds: &'static [&'static str],
    /// 检索引擎轮次按它筛选用例名；非引擎后端为空。
    pub(in crate::services) filter: &'static str,
}

const SQL_ROUNDS: &[&str] = &["task-sql", "search-db"];
const KV_ROUNDS: &[&str] = &["task-kv"];
const ENGINE_ROUNDS: &[&str] = &["search-engines"];

impl Backend {
    pub(in crate::services) const ALL: [Self; 10] = [
        Self::Pg,
        Self::Mysql,
        Self::Tidb,
        Self::Redis,
        Self::Valkey,
        Self::Meili,
        Self::Typesense,
        Self::Clickhouse,
        Self::Elasticsearch,
        Self::Opensearch,
    ];

    pub(in crate::services) fn parse(value: &str) -> Result<Self> {
        match Self::ALL
            .into_iter()
            .find(|backend| backend.label() == value)
        {
            Some(backend) => Ok(backend),
            None => bail!(
                "--backend accepts pg, mysql, tidb, redis, valkey, meili, typesense, clickhouse, es or opensearch, not {value}"
            ),
        }
    }

    pub(in crate::services) fn label(self) -> &'static str {
        match self {
            Self::Pg => "pg",
            Self::Mysql => "mysql",
            Self::Tidb => "tidb",
            Self::Redis => "redis",
            Self::Valkey => "valkey",
            Self::Meili => "meili",
            Self::Typesense => "typesense",
            Self::Clickhouse => "clickhouse",
            Self::Elasticsearch => "es",
            Self::Opensearch => "opensearch",
        }
    }

    pub(in crate::services) fn spec(self) -> Spec {
        let engine = |tag_variable, service, ports, filter| Spec {
            target: Target::Sql(Sql::Pg),
            tag_variable,
            profile: "search",
            services: service,
            ports,
            rounds: ENGINE_ROUNDS,
            filter,
        };
        match self {
            Self::Pg => Spec {
                target: Target::Sql(Sql::Pg),
                tag_variable: "KXED_SERVICES_PG_TAG",
                profile: "",
                services: &["pg"],
                ports: (25432, 26432, 5432),
                rounds: SQL_ROUNDS,
                filter: "",
            },
            Self::Mysql => Spec {
                target: Target::Sql(Sql::Mysql),
                tag_variable: "KXED_SERVICES_MYSQL_TAG",
                profile: "",
                services: &["mysql"],
                ports: (25306, 26306, 3306),
                rounds: SQL_ROUNDS,
                filter: "",
            },
            Self::Tidb => Spec {
                target: Target::Sql(Sql::Tidb),
                tag_variable: "KXED_SERVICES_TIDB_TAG",
                profile: "tidb",
                services: &["tidb", "tidb-init"],
                ports: (25400, 26400, 4000),
                rounds: SQL_ROUNDS,
                filter: "",
            },
            Self::Redis => Spec {
                target: Target::Kv(Kv::Redis),
                tag_variable: "KXED_SERVICES_REDIS_TAG",
                profile: "task",
                services: &["task-redis"],
                ports: (25380, 26380, 6379),
                rounds: KV_ROUNDS,
                filter: "",
            },
            Self::Valkey => Spec {
                target: Target::Kv(Kv::Valkey),
                tag_variable: "KXED_SERVICES_VALKEY_TAG",
                profile: "task",
                services: &["task-valkey"],
                ports: (25381, 26381, 6379),
                rounds: KV_ROUNDS,
                filter: "",
            },
            Self::Meili => engine(
                "KXED_SERVICES_MEILI_TAG",
                &["meili"],
                (25700, 26700, 7700),
                "meilisearch",
            ),
            Self::Typesense => engine(
                "KXED_SERVICES_TYPESENSE_TAG",
                &["typesense"],
                (25108, 26108, 8108),
                "typesense",
            ),
            Self::Clickhouse => engine(
                "KXED_SERVICES_CLICKHOUSE_TAG",
                &["clickhouse"],
                (25123, 26123, 8123),
                "clickhouse",
            ),
            Self::Elasticsearch => engine(
                "KXED_SERVICES_ELASTICSEARCH_TAG",
                &["elasticsearch"],
                (25920, 26920, 9200),
                "elasticsearch",
            ),
            Self::Opensearch => engine(
                "KXED_SERVICES_OPENSEARCH_TAG",
                &["opensearch"],
                (25921, 26921, 9200),
                "opensearch",
            ),
        }
    }
}
