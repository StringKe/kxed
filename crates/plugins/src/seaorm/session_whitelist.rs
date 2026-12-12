//! MySQL / TiDB 会话级 `SET` 语句权威白名单与目标库试跑预检。
//! 用于在发布前暴露 TiDB Cloud Essential 等托管库拒绝的会话变量语句，并通过 `db session check` 对外提供自检入口。

use crate::seaorm::connection::dialect::detect;
use crate::seaorm::pool::release::{MYSQL_SESSION_TIME_ZONE_SQL, TIDB_RESET_SNAPSHOT_SQL};
use crate::seaorm::{AppCtxDatabase, SeaOrmPlugin, SqlDialect};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};

/// 会话语句适用的目标方言范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionDialect {
    /// MySQL 与 TiDB 都会发送。
    MysqlAndTidb,
    /// 仅普通 MySQL 发送（TiDB 不发送）。
    MysqlOnly,
    /// 仅 TiDB 发送（普通 MySQL 不发送）。
    TidbOnly,
}

impl SessionDialect {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MysqlAndTidb => "mysql,tidb",
            Self::MysqlOnly => "mysql",
            Self::TidbOnly => "tidb",
        }
    }

    pub const fn applies_to(self, dialect: SqlDialect) -> bool {
        matches!(
            (self, dialect),
            (Self::MysqlAndTidb, SqlDialect::MySql | SqlDialect::TiDb)
                | (Self::MysqlOnly, SqlDialect::MySql)
                | (Self::TidbOnly, SqlDialect::TiDb)
        )
    }
}

/// kxed 发送给 MySQL / TiDB 的单条会话级 `SET` 语句元数据。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionStatement {
    /// 稳定短标识（如 `seaorm.time_zone`）。
    pub id: &'static str,
    /// 所属子系统（`seaorm` / `task_sql` / `rollups`）。
    pub component: &'static str,
    /// 适用方言范围。
    pub dialect: SessionDialect,
    /// 用于在目标库试跑的安全会话 SQL（仅影响当前连接会话）。
    pub probe_sql: &'static str,
    /// 触发时机说明。
    pub when: &'static str,
}

/// kxed 全仓发送给 MySQL / TiDB 的全部会话级 `SET` 语句权威白名单。
/// 不包含 `SET TRANSACTION ISOLATION LEVEL`（TiDB Cloud Essential 报 1227 拒绝）与 `SET TRANSACTION READ ONLY`（TiDB 拒绝）。
pub const MYSQL_TIDB_SESSION_STATEMENTS: &[SessionStatement] = &[
    SessionStatement {
        id: "seaorm.time_zone",
        component: "seaorm",
        dialect: SessionDialect::MysqlAndTidb,
        probe_sql: MYSQL_SESSION_TIME_ZONE_SQL,
        when: "after_connect on SeaOrmPlugin MySQL/TiDB pools",
    },
    SessionStatement {
        id: "seaorm.max_execution_time",
        component: "seaorm",
        dialect: SessionDialect::MysqlAndTidb,
        probe_sql: "SET SESSION max_execution_time = 30000",
        when: "after_connect when database.statement_timeout is configured",
    },
    SessionStatement {
        id: "seaorm.tidb_reset_snapshot",
        component: "seaorm",
        dialect: SessionDialect::TidbOnly,
        probe_sql: TIDB_RESET_SNAPSHOT_SQL,
        when: "after_release on TiDB pools and after rollups historical snapshot reads",
    },
    SessionStatement {
        id: "task_sql.mysql_session_limits",
        component: "task_sql",
        dialect: SessionDialect::MysqlOnly,
        probe_sql: "SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5, SESSION lock_wait_timeout = 5",
        when: "after_connect on MySQL task storage pools",
    },
    SessionStatement {
        id: "task_sql.mysql_unbounded_ddl",
        component: "task_sql",
        dialect: SessionDialect::MysqlOnly,
        probe_sql: "SET SESSION lock_wait_timeout = 31536000",
        when: "before DDL migrations on MySQL task storage",
    },
    SessionStatement {
        id: "task_sql.tidb_session_limits",
        component: "task_sql",
        dialect: SessionDialect::TidbOnly,
        probe_sql: "SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5, SESSION tidb_idle_transaction_timeout = 5",
        when: "after_connect on TiDB task storage pools",
    },
];

/// 返回指定 SQL 方言需要试跑的全部会话级 `SET` 语句；PostgreSQL 与 SQLite 返回空。
pub fn session_statements_for(dialect: SqlDialect) -> Vec<&'static SessionStatement> {
    MYSQL_TIDB_SESSION_STATEMENTS
        .iter()
        .filter(|stmt| stmt.dialect.applies_to(dialect))
        .collect()
}

/// 单条会话语句的试跑结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProbeResult {
    pub statement: &'static SessionStatement,
    pub ok: bool,
    pub error: Option<String>,
}

/// 目标库会话语句白名单预检汇总。
#[derive(Clone, Debug)]
pub struct SessionPreflightReport {
    pub dialect: SqlDialect,
    pub results: Vec<SessionProbeResult>,
}

impl SessionPreflightReport {
    pub fn is_ok(&self) -> bool {
        self.results.iter().all(|item| item.ok)
    }

    pub fn failed(&self) -> impl Iterator<Item = &SessionProbeResult> {
        self.results.iter().filter(|item| !item.ok)
    }
}

/// 自动探测目标连接真实方言并逐条试跑白名单中的全部会话 `SET` 语句（不短路，一次暴露所有被拒语句）。
pub async fn preflight_session_statements(
    conn: &DatabaseConnection,
) -> Result<SessionPreflightReport, DbErr> {
    let dialect = detect(conn).await?;
    Ok(preflight_session_statements_with(conn, dialect).await)
}

/// 在已知方言下对任意 `ConnectionTrait` 逐条试跑对应白名单语句。
pub async fn preflight_session_statements_with<C: ConnectionTrait + ?Sized>(
    conn: &C,
    dialect: SqlDialect,
) -> SessionPreflightReport {
    let statements = session_statements_for(dialect);
    let mut results = Vec::with_capacity(statements.len());
    for statement in statements {
        match conn.execute_unprepared(statement.probe_sql).await {
            Ok(_) => results.push(SessionProbeResult {
                statement,
                ok: true,
                error: None,
            }),
            Err(error) => results.push(SessionProbeResult {
                statement,
                ok: false,
                error: Some(error.to_string()),
            }),
        }
    }
    SessionPreflightReport { dialect, results }
}

#[derive(Command)]
#[command(
    name = "db session check",
    owners = [SeaOrmPlugin],
    about = "List or preflight-probe every MySQL/TiDB session SET statement issued by kxed"
)]
pub struct DbCheckSession {
    #[arg(
        long,
        value_name = "NAME",
        help = "Probe database.connections.<NAME> instead of the main connection"
    )]
    connection: Option<String>,
    #[arg(
        long,
        help = "List all whitelisted MySQL/TiDB session SET statements without probing the database"
    )]
    list: bool,
}

impl Command for DbCheckSession {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        if self.list {
            let mut table = Table::new(["id", "component", "dialect", "sql", "when"]);
            for stmt in MYSQL_TIDB_SESSION_STATEMENTS {
                table.push([
                    Cell::from(stmt.id),
                    Cell::from(stmt.component),
                    Cell::from(stmt.dialect.as_str()),
                    Cell::from(stmt.probe_sql),
                    Cell::from(stmt.when),
                ]);
            }
            return Ok(table.into());
        }
        let conn = match self.connection.as_deref() {
            Some(name) => ctx.db_of(name)?,
            None => ctx.db()?,
        };
        let report = preflight_session_statements(&conn).await.map_err(|error| {
            crate::seaorm::connection::cause::warn("db session check dialect probe failed", &error);
            AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "failed to detect database dialect before session preflight",
            )
        })?;
        let mut table = Table::new(["id", "component", "status", "sql", "error"]);
        for item in &report.results {
            table.push([
                Cell::from(item.statement.id),
                Cell::from(item.statement.component),
                Cell::from(if item.ok { "PASS" } else { "FAIL" }),
                Cell::from(item.statement.probe_sql),
                Cell::opt(item.error.clone()),
            ]);
        }
        let table = table.empty(format!(
            "No MySQL/TiDB session SET statements apply to dialect {:?}.",
            report.dialect
        ));
        if report.is_ok() {
            Ok(table.into())
        } else {
            Ok(Output::from(table).failed())
        }
    }
}
