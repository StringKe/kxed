use kxed::audit::ActorIdKind;
use kxed::task::storage::SqlTaskStore;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, TransactionTrait};
use std::time::Duration;

const TABLES: [&str; 5] = [
    "kxed_task_graph_children",
    "kxed_task_graphs",
    "kxed_cron_occurrences",
    "kxed_cron_schedules",
    "kxed_task_records",
];

pub struct Fixture {
    pub namespace: String,
    database: DatabaseConnection,
}

impl Fixture {
    pub async fn new(url: &str) -> Result<Self, String> {
        if !url.starts_with("postgres://")
            && !url.starts_with("postgresql://")
            && !url.starts_with("mysql://")
        {
            return Err("shared Task benchmark requires a PostgreSQL or MySQL datasource".into());
        }
        let mut options = ConnectOptions::new(url);
        options
            .max_connections(2)
            .connect_timeout(Duration::from_secs(5))
            .acquire_timeout(Duration::from_secs(5))
            .sqlx_logging(false);
        let database = Database::connect(options)
            .await
            .map_err(|_| "benchmark database unavailable")?;
        SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
            .await
            .map_err(|error| error.to_string())?;
        let namespace = format!("kxed-bench-{}", uuid::Uuid::new_v4());
        let fixture = Self {
            namespace,
            database,
        };
        for table in TABLES {
            fixture.require_empty(&fixture.database, table).await?;
        }
        Ok(fixture)
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        let result = self.delete_owned_rows().await;
        let close = self
            .database
            .close_by_ref()
            .await
            .map_err(|_| "benchmark database close failed".to_string());
        match (result, close) {
            (Ok(rows), Ok(())) => Ok(rows),
            (Err(left), Err(right)) => Err(format!("{left}; {right}")),
            (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        }
    }

    async fn delete_owned_rows(&self) -> Result<u64, String> {
        let transaction = self
            .database
            .begin()
            .await
            .map_err(|_| "benchmark cleanup transaction failed")?;
        let mut rows = 0;
        for table in TABLES {
            let query = Query::delete()
                .from_table(table)
                .and_where(Expr::col("namespace").eq(self.namespace.clone()))
                .to_owned();
            rows += transaction
                .execute(&query)
                .await
                .map_err(|_| format!("benchmark cleanup failed for {table}"))?
                .rows_affected();
            self.require_empty(&transaction, table).await?;
        }
        transaction
            .commit()
            .await
            .map_err(|_| "benchmark cleanup commit failed")?;
        Ok(rows)
    }

    async fn require_empty(
        &self,
        database: &impl ConnectionTrait,
        table: &'static str,
    ) -> Result<(), String> {
        let query = Query::select()
            .expr(Expr::val(1))
            .from(table)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .limit(1)
            .to_owned();
        if database
            .query_one(&query)
            .await
            .map_err(|_| "benchmark namespace query failed")?
            .is_some()
        {
            return Err(format!("benchmark namespace was not empty in {table}"));
        }
        Ok(())
    }
}
