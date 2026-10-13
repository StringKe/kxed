use super::Row;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};
use std::time::Duration;

const TABLE: &str = "kxed_bench_task_ledger";
const COLUMNS: [&str; 5] = [
    "namespace",
    "task_id",
    "pid",
    "attempt",
    "written_at_micros",
];

pub struct Store {
    namespace: String,
    database: DatabaseConnection,
}

impl Store {
    pub async fn open(url: &str, namespace: &str) -> Result<Self, String> {
        let mut options = ConnectOptions::new(url);
        options
            .max_connections(2)
            .connect_timeout(Duration::from_secs(2))
            .acquire_timeout(Duration::from_secs(2))
            .sqlx_logging(false);
        let database = Database::connect(options)
            .await
            .map_err(|_| "ledger database unavailable")?;
        Ok(Self {
            namespace: namespace.to_owned(),
            database,
        })
    }

    pub async fn create_table(&self) -> Result<(), String> {
        self.database
            .execute_unprepared(&format!("CREATE TABLE IF NOT EXISTS {TABLE} (namespace VARCHAR(128) NOT NULL, task_id VARCHAR(64) NOT NULL, pid BIGINT NOT NULL, attempt BIGINT NOT NULL, written_at_micros BIGINT NOT NULL)"))
            .await
            .map(drop)
            .map_err(|error| format!("create ledger table: {error}"))
    }

    pub async fn append(&self, row: &Row) -> Result<(), String> {
        let query = Query::insert()
            .into_table(TABLE)
            .columns(COLUMNS)
            .values_panic([
                Expr::val(self.namespace.clone()),
                Expr::val(row.task.clone()),
                Expr::val(i64::from(row.pid)),
                Expr::val(i64::from(row.attempt)),
                Expr::val(row.written_at_micros as i64),
            ])
            .to_owned();
        self.database
            .execute(&query)
            .await
            .map(drop)
            .map_err(|error| format!("ledger append: {error}"))
    }

    pub async fn rows(&self) -> Result<Vec<Row>, String> {
        let query = Query::select()
            .columns(COLUMNS[1..].iter().copied())
            .from(TABLE)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|error| format!("ledger read: {error}"))?;
        rows.iter()
            .map(|row| {
                let number = |column: &str| {
                    row.try_get::<i64>("", column)
                        .map_err(|error| format!("ledger column {column}: {error}"))
                };
                Ok(Row {
                    task: row
                        .try_get::<String>("", "task_id")
                        .map_err(|error| format!("ledger column task_id: {error}"))?,
                    pid: u32::try_from(number("pid")?).map_err(|_| "ledger pid out of range")?,
                    attempt: u32::try_from(number("attempt")?)
                        .map_err(|_| "ledger attempt out of range")?,
                    written_at_micros: u64::try_from(number("written_at_micros")?)
                        .map_err(|_| "ledger timestamp out of range")?,
                })
            })
            .collect()
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        let query = Query::delete()
            .from_table(TABLE)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .to_owned();
        let deleted = self
            .database
            .execute(&query)
            .await
            .map_err(|error| format!("ledger cleanup: {error}"))?
            .rows_affected();
        self.database
            .close_by_ref()
            .await
            .map_err(|_| "ledger database close failed")?;
        Ok(deleted)
    }
}
