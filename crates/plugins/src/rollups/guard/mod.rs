//! 来源表写入护栏 `WriteGuard` 与显式豁免作用域 `untracked` / `within_migration`：拦截未刷游标列的 UPDATE 及未同事务打标的落桶列修改与硬删除。

mod sql;

use crate::rollups::config::RollupsGuardMode;
use crate::rollups::error::RollupError;
use crate::rollups::model::WatchedTableRule;
use parking_lot::RwLock;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, ExecResult, Statement,
    TransactionTrait,
};
use sql::{evaluate_violation, normalize_ident, parse_mutation_sql};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;

tokio::task_local! {
    static UNTRACKED_REASON: &'static str;
    static IN_MIGRATION: bool;
    static TX_MARKED_ROLLUPS: Arc<parking_lot::Mutex<BTreeSet<String>>>;
}

/// 在显式声明原因的作用域内豁免写入护栏（用于与任何汇总无关且有意不刷游标列的批量写）。
pub async fn untracked<F, T>(reason: &'static str, future: F) -> T
where
    F: Future<Output = T>,
{
    UNTRACKED_REASON.scope(reason, future).await
}

/// 迁移执行作用域内自动豁免写入护栏并跳过打标。
pub async fn within_migration<F, T>(future: F) -> T
where
    F: Future<Output = T>,
{
    IN_MIGRATION.scope(true, future).await
}

/// 判断当前异步任务是否处于 `untracked` 豁免作用域内。
pub fn is_untracked() -> bool {
    UNTRACKED_REASON.try_with(|_| true).unwrap_or(false)
}

/// 判断当前异步任务是否处于迁移执行作用域内。
pub fn is_within_migration() -> bool {
    IN_MIGRATION.try_with(|flag| *flag).unwrap_or(false)
}

/// 为事务执行建立任务局部已打标集合作用域；作用域内调用 `rollup_mark` 会自动登记。
pub async fn within_marked_tx<F, T>(future: F) -> T
where
    F: Future<Output = T>,
{
    TX_MARKED_ROLLUPS
        .scope(Arc::new(parking_lot::Mutex::new(BTreeSet::new())), future)
        .await
}

pub(crate) fn record_tx_mark(rollup: &str) {
    let _ = TX_MARKED_ROLLUPS.try_with(|set| {
        set.lock().insert(rollup.to_owned());
    });
}

fn current_tx_marks() -> BTreeSet<String> {
    TX_MARKED_ROLLUPS
        .try_with(|set| set.lock().clone())
        .unwrap_or_default()
}

/// 来源表写入护栏：跟踪全部已注册汇总表的来源表规则、游标列与落桶监视列。
#[derive(Clone)]
pub struct WriteGuard {
    mode: RollupsGuardMode,
    rules: Arc<RwLock<BTreeMap<String, Vec<WatchedTableRule>>>>,
    untracked_columns: Arc<RwLock<BTreeMap<String, BTreeSet<String>>>>,
}

impl WriteGuard {
    pub fn new(mode: RollupsGuardMode) -> Self {
        Self {
            mode,
            rules: Arc::new(RwLock::new(BTreeMap::new())),
            untracked_columns: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    pub fn mode(&self) -> RollupsGuardMode {
        self.mode
    }

    #[must_use]
    pub fn with_mode(mut self, mode: RollupsGuardMode) -> Self {
        self.mode = mode;
        self
    }

    /// 登记一条来源表监视规则。
    pub fn register_rule(&self, mut rule: WatchedTableRule) {
        rule.table = normalize_ident(&rule.table);
        rule.cursor_column = rule.cursor_column.as_deref().map(normalize_ident);
        rule.watched_columns = rule
            .watched_columns
            .into_iter()
            .map(|col| normalize_ident(&col))
            .collect();
        self.rules
            .write()
            .entry(rule.table.clone())
            .or_default()
            .push(rule);
    }

    /// 登记无需刷游标列的框架/业务无关列（如 `users.remember_token`）。
    pub fn register_untracked_column(&self, table: &str, column: &str) {
        self.untracked_columns
            .write()
            .entry(normalize_ident(table))
            .or_default()
            .insert(normalize_ident(column));
    }

    /// 检查单条 SQL 语句是否违反已注册来源表的游标更新或同事务打标约束。
    pub fn check_sql(&self, sql: &str) -> Result<(), RollupError> {
        let marked = current_tx_marks();
        self.check_sql_with_marks(sql, &marked)
    }

    /// 使用显式传入的同事务已打标汇总表集合检查 SQL 语句。
    pub fn check_sql_with_marks(
        &self,
        sql: &str,
        marked_rollups: &BTreeSet<String>,
    ) -> Result<(), RollupError> {
        if self.mode == RollupsGuardMode::Off || is_untracked() || is_within_migration() {
            return Ok(());
        }
        let Some(parsed) = parse_mutation_sql(sql) else {
            return Ok(());
        };
        let rules = {
            let guard = self.rules.read();
            guard.get(&parsed.table).cloned()
        };
        let Some(rules) = rules else {
            return Ok(());
        };
        let ignored = self
            .untracked_columns
            .read()
            .get(&parsed.table)
            .cloned()
            .unwrap_or_default();

        if let Some(violation) = evaluate_violation(&parsed, &rules, &ignored, marked_rollups) {
            match self.mode {
                RollupsGuardMode::Off => Ok(()),
                RollupsGuardMode::Warn => {
                    tracing::warn!(
                        table = %parsed.table,
                        error = %violation,
                        "rollups write guard detected unmarked source write"
                    );
                    Ok(())
                }
                RollupsGuardMode::Enforce => Err(RollupError::UnmarkedSourceWrite(violation)),
            }
        } else {
            Ok(())
        }
    }

    /// 包装数据库连接，使通过包装句柄发出的 `UPDATE`/`DELETE` 与事务自动受护栏检查。
    pub fn guard_connection(&self, db: DatabaseConnection) -> GuardedConnection {
        GuardedConnection {
            db,
            guard: self.clone(),
        }
    }
}

/// 受 `WriteGuard` 保护的 SeaORM 连接包装，可在开发与测试期直接阻断违规写入。
#[derive(Clone)]
pub struct GuardedConnection {
    db: DatabaseConnection,
    guard: WriteGuard,
}

impl GuardedConnection {
    pub fn inner(&self) -> &DatabaseConnection {
        &self.db
    }

    pub async fn execute_unprepared(&self, sql: &str) -> Result<ExecResult, RollupError> {
        self.guard.check_sql(sql)?;
        self.db
            .execute_unprepared(sql)
            .await
            .map_err(|error| RollupError::database("guarded execute_unprepared", &error))
    }

    pub async fn execute_raw(&self, stmt: Statement) -> Result<ExecResult, RollupError> {
        self.guard.check_sql(&stmt.sql)?;
        self.db
            .execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("guarded execute_raw", &error))
    }

    pub async fn begin(&self) -> Result<GuardedTransaction, RollupError> {
        let txn = self
            .db
            .begin()
            .await
            .map_err(|error| RollupError::database("guarded begin", &error))?;
        Ok(GuardedTransaction {
            txn,
            guard: self.guard.clone(),
            marked: BTreeSet::new(),
        })
    }
}

/// 受 `WriteGuard` 保护的 SeaORM 事务包装，跟踪本事务内已打标的汇总表。
pub struct GuardedTransaction {
    txn: DatabaseTransaction,
    guard: WriteGuard,
    marked: BTreeSet<String>,
}

impl GuardedTransaction {
    pub fn txn(&self) -> &DatabaseTransaction {
        &self.txn
    }

    /// 登记当前事务已为 `rollup` 写入切片标记。
    pub fn mark_recorded(&mut self, rollup: &str) {
        self.marked.insert(rollup.to_owned());
        record_tx_mark(rollup);
    }

    pub async fn execute_unprepared(&self, sql: &str) -> Result<ExecResult, RollupError> {
        let mut combined = self.marked.clone();
        combined.extend(current_tx_marks());
        self.guard.check_sql_with_marks(sql, &combined)?;
        self.txn
            .execute_unprepared(sql)
            .await
            .map_err(|error| RollupError::database("guarded tx execute_unprepared", &error))
    }

    pub async fn execute_raw(&self, stmt: Statement) -> Result<ExecResult, RollupError> {
        let mut combined = self.marked.clone();
        combined.extend(current_tx_marks());
        self.guard.check_sql_with_marks(&stmt.sql, &combined)?;
        self.txn
            .execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("guarded tx execute_raw", &error))
    }

    pub async fn commit(self) -> Result<(), RollupError> {
        self.txn
            .commit()
            .await
            .map_err(|error| RollupError::database("guarded tx commit", &error))
    }

    pub async fn rollback(self) -> Result<(), RollupError> {
        self.txn
            .rollback()
            .await
            .map_err(|error| RollupError::database("guarded tx rollback", &error))
    }
}
