//! 记录经 SeaORM 执行语句的耗时直方图与 TRACE 诊断事件；慢语句日志由 SQLx 按 `database.slow_statement_threshold` 独立输出。

use sea_orm::metric::Info;
use sea_orm::{DatabaseConnection, DbBackend};

pub(crate) const QUERY_DURATION: &str = "kxed_database_query_duration_seconds";

const KINDS: [&str; 4] = ["select", "insert", "update", "delete"];

/// 连接的每个 clone 复制安装当时的回调，所以在建连后、交出连接前安装。
pub(crate) fn install(connection: &mut DatabaseConnection) {
    connection.set_metric_callback(record);
}

fn record(info: &Info<'_>) {
    let outcome = if info.failed { "error" } else { "ok" };
    metrics::histogram!(
        QUERY_DURATION,
        "operation" => kind(&info.statement.sql),
        "outcome" => outcome
    )
    .record(info.elapsed.as_secs_f64());
    statement_executed(info);
    crate::seaorm::trace::record_query(info);
}

/// 在执行语句的请求 span 内写一条 TRACE，进程内请求记录（`kxed-plugins::inspect`）据此统计每个请求的语句；只带占位符形式的 SQL 文本、方言与耗时，绑定参数 `statement.values` 不进日志；方言决定读者怎样切分字面量。
fn statement_executed(info: &Info<'_>) {
    let backend = match info.statement.db_backend {
        DbBackend::Postgres => "postgres",
        DbBackend::MySql => "mysql",
        DbBackend::Sqlite => "sqlite",
        _ => "unknown",
    };
    tracing::trace!(
        target: "kxed_plugins::seaorm::query_metrics",
        sql = info.statement.sql.as_str(),
        backend,
        elapsed_ms = info.elapsed.as_secs_f64() * 1000.0,
        failed = info.failed,
        "SQL statement executed"
    );
}

/// label 只取语句的首个关键字并归到固定集合：SQL 文本与绑定参数不进指标，序列数不随业务语句增长。
pub(crate) fn kind(sql: &str) -> &'static str {
    let keyword = sql
        .trim_start()
        .split(|letter: char| !letter.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    KINDS
        .into_iter()
        .find(|kind| keyword.eq_ignore_ascii_case(kind))
        .unwrap_or("other")
}
