//! 外部服务端版本的下限判定，Task 存储与 Search 在 connect 阶段共用。
//! 只拒绝能确认低于下限的明确版本；形态认不出来（MariaDB、Aurora、托管变体、空串）一律放行并记一条 warn，不让合法部署起不来。

use std::fmt;

/// 被检查的服务端；`Mysql` 的版本串里带 `-TiDB-` 时按 TiDB 的下限判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    Postgres,
    Mysql,
    Tidb,
    Redis,
    Valkey,
    Elasticsearch,
    Opensearch,
    Clickhouse,
    Meilisearch,
    Typesense,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Supported,
    /// 版本明确低于下限；`floor` 是文档里写的下限，带服务端名。
    Unsupported {
        found: String,
        floor: String,
    },
    /// 版本串认不出来，不拒绝。
    Unrecognized,
}

impl Server {
    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::Tidb => "TiDB",
            Self::Redis => "Redis",
            Self::Valkey => "Valkey",
            Self::Elasticsearch => "Elasticsearch",
            Self::Opensearch => "OpenSearch",
            Self::Clickhouse => "ClickHouse",
            Self::Meilisearch => "Meilisearch",
            Self::Typesense => "Typesense",
        }
    }

    /// 受支持的最低 `(主版本, 次版本)`，与 TASK-STORAGE.md 和 SEARCH.md 的版本表一致。
    pub fn floor(self) -> (u32, u32) {
        match self {
            Self::Postgres => (14, 0),
            Self::Mysql => (8, 0),
            Self::Tidb => (8, 1),
            Self::Redis => (6, 2),
            Self::Valkey => (7, 2),
            Self::Elasticsearch => (8, 0),
            Self::Opensearch => (3, 5),
            Self::Clickhouse => (23, 8),
            Self::Meilisearch => (1, 6),
            Self::Typesense => (0, 25),
        }
    }

    /// 判定一个版本串。PostgreSQL 传 `SHOW server_version_num` 的整数，Redis 与 Valkey 传 `INFO server` 的全文，其余传各自的版本串。
    pub fn judge(self, raw: &str) -> Verdict {
        let (server, version) = match self {
            Self::Postgres => (self, postgres(raw)),
            Self::Redis | Self::Valkey => redis_family(self, raw),
            Self::Mysql | Self::Tidb => mysql_family(raw),
            _ => (self, leading(raw)),
        };
        let Some((major, minor)) = version else {
            return Verdict::Unrecognized;
        };
        let (floor_major, floor_minor) = server.floor();
        if (major, minor) >= (floor_major, floor_minor) {
            return Verdict::Supported;
        }
        Verdict::Unsupported {
            found: format!("{} {major}.{minor}", server.name()),
            floor: format!("{} {}", server.name(), floor_text(server)),
        }
    }

    /// 低于下限返回错误文本；认不出来的版本只记日志。
    pub fn ensure(self, raw: &str) -> Result<(), String> {
        match self.judge(raw) {
            Verdict::Supported => Ok(()),
            Verdict::Unsupported { found, floor } => {
                Err(format!("{found} is below the supported floor {floor}"))
            }
            Verdict::Unrecognized => {
                tracing::warn!(
                    server = self.name(),
                    "server version is not recognized; the version floor check is skipped"
                );
                Ok(())
            }
        }
    }
}

impl fmt::Display for Server {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

fn floor_text(server: Server) -> String {
    match server.floor() {
        (major, 0) => major.to_string(),
        (major, minor) => format!("{major}.{minor}"),
    }
}

/// `server_version_num` 形如 `120004`（12.4）或 `150002`（15.2）：主版本乘 10000 加次版本。
fn postgres(raw: &str) -> Option<(u32, u32)> {
    let number: u32 = raw.trim().parse().ok()?;
    (number >= 100_000).then_some((number / 10_000, number % 10_000))
}

/// 版本串开头的 `主.次`，允许 `v` 前缀与任意后缀。
fn leading(raw: &str) -> Option<(u32, u32)> {
    let raw = raw.trim().trim_start_matches('v');
    let mut parts = raw.split(|ch: char| !ch.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    raw.contains('.').then_some((major, minor))
}

/// TiDB 的 `VERSION()` 是 `8.0.11-TiDB-v8.5.8`，前半段是它兼容的 MySQL 版本，要按后半段判定；MariaDB 与 Aurora 的形态各不相同，不判定。
fn mysql_family(raw: &str) -> (Server, Option<(u32, u32)>) {
    if let Some((_, tidb)) = raw.split_once("-TiDB-") {
        return (Server::Tidb, leading(tidb));
    }
    if raw.contains("MariaDB") || raw.contains("aurora") {
        return (Server::Mysql, None);
    }
    (Server::Mysql, leading(raw))
}

/// Valkey 为兼容固定报告 `redis_version:7.2.4`，带 `valkey_version` 时那一行才是真版本，且按 Valkey 的下限判定。
fn redis_family(requested: Server, info: &str) -> (Server, Option<(u32, u32)>) {
    let field = |name: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    match (field("valkey_version"), field("redis_version")) {
        (Some(valkey), _) => (Server::Valkey, leading(valkey)),
        (None, Some(redis)) => (requested, leading(redis)),
        (None, None) => (requested, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsupported(server: Server, raw: &str) -> bool {
        matches!(server.judge(raw), Verdict::Unsupported { .. })
    }

    #[test]
    fn postgres_below_fourteen_is_rejected_from_the_numeric_version() {
        assert!(unsupported(Server::Postgres, "130021"));
        assert_eq!(Server::Postgres.judge("140000"), Verdict::Supported);
        assert_eq!(Server::Postgres.judge("180006"), Verdict::Supported);
        assert_eq!(
            Server::Postgres.judge("not a number"),
            Verdict::Unrecognized
        );
    }

    #[test]
    fn mysql_and_tidb_forms_are_judged_by_their_own_floor() {
        assert!(unsupported(Server::Mysql, "5.7.44"));
        assert_eq!(Server::Mysql.judge("8.0.41"), Verdict::Supported);
        assert_eq!(Server::Mysql.judge("8.4.11"), Verdict::Supported);
        assert_eq!(
            Server::Mysql.judge("8.0.11-TiDB-v8.5.8"),
            Verdict::Supported
        );
        assert!(unsupported(Server::Mysql, "8.0.11-TiDB-v7.5.5"));
        assert_eq!(Server::Tidb.judge("8.0.11-TiDB-v8.1.2"), Verdict::Supported);
    }

    #[test]
    fn unrecognized_forms_pass_instead_of_blocking_a_valid_deployment() {
        for raw in ["10.11.6-MariaDB", "8.0.mysql_aurora.3.04.0", "", "latest"] {
            assert_eq!(Server::Mysql.judge(raw), Verdict::Unrecognized, "{raw:?}");
            assert!(Server::Mysql.ensure(raw).is_ok());
        }
    }

    #[test]
    fn redis_family_reads_the_real_server_from_info() {
        let redis = "# Server\r\nredis_version:6.0.20\r\nredis_mode:standalone\r\n";
        assert!(unsupported(Server::Redis, redis));
        let valkey = "redis_version:7.2.4\r\nvalkey_version:8.1.1\r\n";
        assert_eq!(Server::Redis.judge(valkey), Verdict::Supported);
        let old_valkey = "redis_version:7.2.4\r\nvalkey_version:7.0.0\r\n";
        assert!(unsupported(Server::Valkey, old_valkey));
        assert_eq!(Server::Valkey.judge("# Server\r\n"), Verdict::Unrecognized);
    }

    #[test]
    fn search_engine_versions_use_their_native_strings() {
        assert!(unsupported(Server::Elasticsearch, "7.17.9"));
        assert_eq!(Server::Elasticsearch.judge("8.19.5"), Verdict::Supported);
        assert!(unsupported(Server::Opensearch, "3.4.0"));
        assert_eq!(Server::Opensearch.judge("3.9.0"), Verdict::Supported);
        assert!(unsupported(Server::Clickhouse, "22.12.3.5"));
        assert_eq!(Server::Clickhouse.judge("26.8.15.10"), Verdict::Supported);
        assert!(unsupported(Server::Meilisearch, "v1.3.0"));
        assert_eq!(Server::Meilisearch.judge("v1.54.3"), Verdict::Supported);
        assert!(unsupported(Server::Typesense, "0.24.1"));
        assert_eq!(Server::Typesense.judge("30.2"), Verdict::Supported);
    }

    #[test]
    fn refusal_names_the_found_version_and_the_documented_floor() {
        let error = Server::Postgres.ensure("120022").unwrap_err();
        assert_eq!(
            error,
            "PostgreSQL 12.22 is below the supported floor PostgreSQL 14"
        );
        let tidb = Server::Mysql.ensure("8.0.11-TiDB-v7.5.5").unwrap_err();
        assert_eq!(tidb, "TiDB 7.5 is below the supported floor TiDB 8.1");
    }
}
