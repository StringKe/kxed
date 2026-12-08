//! 演示与初始数据：`Seeder` 经 `SeaOrmPlugin::seed`（具名连接用 `seed_of`）登记，只在 `db seed` 与 `migrate refresh|fresh --seed` 里执行，服务进程启动时不执行。事务与多进程语义见 `README.md` 的「Seeder」。

mod command;

use crate::seaorm::SeaOrmPlugin;
use kxed_core::{AppCtx, AppErr};
use sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::OnceCell;

#[cfg(feature = "seaorm-migration")]
pub(crate) use command::seeders;

const NOT_REGISTERED: &str =
    "SeaOrmPlugin has no seeder; register one with SeaOrmPlugin::new().seed::<DemoSeeder>()";

pub(crate) const NOT_REGISTERED_CODE: &str = "seeder_not_registered";

const NOT_FOUND_CODE: &str = "seeder_not_found";

/// 一组演示或初始数据。实现写在应用里，用 [`SeaOrmPlugin::seed`] 登记；`--class` 按类型名（不含模块路径）选中它。
/// ```
/// use kxed_core::AppErr;
/// use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
/// use kxed_plugins::seaorm::{Seed, Seeder, SeaOrmPlugin};
///
/// struct DemoSeeder;
///
/// impl Seeder for DemoSeeder {
///     async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
///         let db = seed.db().await?;
///         db.execute_unprepared("INSERT INTO notes (title) VALUES ('hello')").await?;
///         Ok(())
///     }
/// }
///
/// let plugin = SeaOrmPlugin::new().seed::<DemoSeeder>();
/// # let _ = plugin;
/// ```
pub trait Seeder: 'static {
    /// 失败时本次运行已写的数据随 [`Seed::db`] 的事务回滚，跳过剩余 seeder。
    fn run(seed: &Seed<'_>) -> impl Future<Output = Result<(), AppErr>> + Send;
}

/// 一次播种运行的上下文，同一次运行里的全部 seeder 共用。
pub struct Seed<'a> {
    ctx: &'a AppCtx,
    connection: &'a DatabaseConnection,
    transaction: OnceCell<DatabaseTransaction>,
}

impl Seed<'_> {
    /// 命令进程的上下文：读配置、取其他 plugin 的 state。
    pub fn ctx(&self) -> &AppCtx {
        self.ctx
    }

    /// 本次运行的写事务，第一次调用时开启；全部 seeder 成功后提交，任一失败则回滚。取连接或 `BEGIN` 失败时返回错误。
    /// 只经其他 service 写数据的 seeder 不调用它，就不会占着 SQLite 的写锁去等那个 service 的连接。
    pub async fn db(&self) -> Result<&DatabaseTransaction, DbErr> {
        self.transaction
            .get_or_try_init(|| begin_write(self.connection))
            .await
    }
}

/// SQLite 用 `BEGIN IMMEDIATE`：先读后写的事务在升级写锁时会直接 BUSY，不排队。
async fn begin_write(db: &DatabaseConnection) -> Result<DatabaseTransaction, DbErr> {
    let options = TransactionOptions {
        sqlite_transaction_mode: (db.get_database_backend() == DbBackend::Sqlite)
            .then_some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    db.begin_with_options(options).await
}

type SeedFuture<'a> = Pin<Box<dyn Future<Output = Result<(), AppErr>> + Send + 'a>>;

/// 登记时把 `S` 固定成函数指针，plugin 与 [`Seeders`] 都不必带类型参数。
#[derive(Clone, Copy)]
pub(crate) struct Registered {
    name: &'static str,
    run: for<'a> fn(&'a Seed<'a>) -> SeedFuture<'a>,
}

fn erased<'a, S: Seeder>(seed: &'a Seed<'a>) -> SeedFuture<'a> {
    Box::pin(S::run(seed))
}

impl Registered {
    pub(crate) fn of<S: Seeder>() -> Self {
        Self {
            name: short_name::<S>(),
            run: erased::<S>,
        }
    }
}

/// `my_app::seed::DemoSeeder` 的 `DemoSeeder`。
fn short_name<S: 'static>() -> &'static str {
    let full = std::any::type_name::<S>();
    full.rsplit("::").next().unwrap_or(full)
}

impl SeaOrmPlugin {
    /// 登记一个 [`Seeder`]，可以多次调用，`db seed` 按登记顺序执行。服务进程启动时不执行。
    pub fn seed<S: Seeder>(mut self) -> Self {
        self.seeders.push(Registered::of::<S>());
        self
    }
}

/// `SeaOrmPlugin::seed` 登记的全部 seeder，`start` 时作为 state 发布；`db seed` 调用的就是 [`Self::run`]。
pub struct Seeders {
    connection: Arc<DatabaseConnection>,
    registered: Vec<Registered>,
}

impl Seeders {
    pub(crate) fn new(connection: Arc<DatabaseConnection>, registered: Vec<Registered>) -> Self {
        Self {
            connection,
            registered,
        }
    }

    /// 登记顺序下的 seeder 名。
    pub fn names(&self) -> Vec<&'static str> {
        self.registered.iter().map(|seeder| seeder.name).collect()
    }

    /// `only` 为 `None` 时是全部 seeder 的名字，校验口径与 [`Self::select`] 一致。
    pub(crate) fn select_names(&self, only: Option<&str>) -> Result<Vec<&'static str>, AppErr> {
        Ok(self
            .select(only)?
            .into_iter()
            .map(|seeder| seeder.name)
            .collect())
    }

    /// `only` 为 `None` 时是全部 seeder。没有登记任何 seeder 是 422 `seeder_not_registered`，名字不存在是 422 `seeder_not_found`。
    pub(crate) fn select(&self, only: Option<&str>) -> Result<Vec<Registered>, AppErr> {
        if self.registered.is_empty() {
            return Err(AppErr::unprocessable(NOT_REGISTERED).with_code(NOT_REGISTERED_CODE));
        }
        let Some(only) = only else {
            return Ok(self.registered.clone());
        };
        let selected: Vec<Registered> = self
            .registered
            .iter()
            .filter(|seeder| seeder.name == only)
            .copied()
            .collect();
        if selected.is_empty() {
            let known = self.names().join(", ");
            return Err(AppErr::unprocessable(format!(
                "no seeder is named {only}; registered seeders: {known}"
            ))
            .with_code(NOT_FOUND_CODE));
        }
        Ok(selected)
    }

    /// 按登记顺序执行全部 seeder（`only` 给出名字时只执行那一个），返回执行过的 seeder 名。
    /// # Errors
    /// 第一个失败的 seeder 的错误；此前经 [`Seed::db`] 写入的数据已回滚。提交失败时返回提交的错误。
    pub async fn run(&self, ctx: &AppCtx, only: Option<&str>) -> Result<Vec<&'static str>, AppErr> {
        let selected = self.select(only)?;
        let seed = Seed {
            ctx,
            connection: &self.connection,
            transaction: OnceCell::new(),
        };
        let mut outcome = Ok(());
        for seeder in &selected {
            outcome = (seeder.run)(&seed).await;
            if outcome.is_err() {
                break;
            }
        }
        match (outcome, seed.transaction.into_inner()) {
            (Ok(()), Some(transaction)) => transaction.commit().await?,
            (Ok(()), None) => {}
            (Err(error), Some(transaction)) => {
                if let Err(rollback) = transaction.rollback().await {
                    crate::seaorm::connection::cause::warn(
                        "seed transaction rollback failed",
                        &rollback,
                    );
                }
                return Err(error);
            }
            (Err(error), None) => return Err(error),
        }
        Ok(selected.iter().map(|seeder| seeder.name).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::short_name;

    struct DemoSeeder;

    #[test]
    fn a_seeder_is_named_by_its_type_without_the_module_path() {
        assert_eq!(short_name::<DemoSeeder>(), "DemoSeeder");
    }
}
