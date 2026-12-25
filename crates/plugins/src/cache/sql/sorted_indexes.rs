use super::schema::specs;
use crate::cache::CacheTables;
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{SqlDialect, dialect};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, Statement, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

pub(super) struct CacheSortedSetsIndexesMigration {
    pub(super) tables: CacheTables,
}

impl MigrationName for CacheSortedSetsIndexesMigration {
    fn name(&self) -> &str {
        "m20261211_000001_kxed_cache_sorted_sets_indexes"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for CacheSortedSetsIndexesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_sorted_sets_indexes(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        rebuild(db, sql_dialect, &self.tables, false).await
    }
}

pub(super) async fn ensure_sorted_sets_indexes(
    connection: &(impl ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>),
    sql_dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    rebuild(connection, sql_dialect, tables, true).await
}

async fn rebuild(
    connection: &(impl ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>),
    sql_dialect: SqlDialect,
    tables: &CacheTables,
    upgrade: bool,
) -> Result<(), DbErr> {
    let [_, _, mut rank, expiry] = specs(tables, sql_dialect);
    if !upgrade {
        rank.columns = "set_key, score, member";
    }
    let indexes = [rank, expiry];
    let [rank, expiry] = &indexes;
    let desired = if upgrade { &indexes[..] } else { &indexes[..1] };
    if sql_dialect.is_mysql_family() {
        let has_rank = replaceable(connection, rank).await?;
        if !upgrade && replaceable(connection, expiry).await? {
            drop_mysql_index(connection, expiry).await?;
        }
        if has_rank
            && (!upgrade
                || mysql_score_collation(connection, rank)
                    .await?
                    .is_some_and(|value| !value.eq_ignore_ascii_case("D")))
        {
            drop_mysql_index(connection, rank).await?;
        }
        return indexes::repair(connection, desired).await;
    }

    let (transaction, schema) = indexes::begin_change(connection, &tables.sorted_sets).await?;
    for index in &indexes {
        if upgrade && index.name == expiry.name {
            continue;
        }
        if replaceable(&transaction, index).await? {
            transaction
                .execute_unprepared(&format!("DROP INDEX {schema}.{}", index.name))
                .await?;
        }
    }
    for index in desired {
        transaction.execute_unprepared(&index.separate()).await?;
    }
    indexes::repair(&transaction, desired).await?;
    transaction.commit().await
}

async fn replaceable(db: &impl ConnectionTrait, index: &Index<'_>) -> Result<bool, DbErr> {
    if !indexes::present(db, std::slice::from_ref(index)).await? {
        return Ok(false);
    }
    if !indexes::definition_matches(db, index).await? {
        return Err(DbErr::Custom(format!(
            "unexpected index {} on {}",
            index.name, index.table
        )));
    }
    Ok(true)
}

async fn drop_mysql_index(db: &impl ConnectionTrait, index: &Index<'_>) -> Result<(), DbErr> {
    db.execute_unprepared(&format!("DROP INDEX {} ON {}", index.name, index.table))
        .await
        .map(drop)
}

async fn mysql_score_collation(
    connection: &impl ConnectionTrait,
    rank: &Index<'_>,
) -> Result<Option<String>, DbErr> {
    let stmt = Statement::from_sql_and_values(
        connection.get_database_backend(),
        "SELECT CAST(COLLATION AS CHAR) FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = ? \
         AND index_name = ? AND column_name = 'score' LIMIT 1",
        [rank.table.into(), rank.name.as_str().into()],
    );
    let row = connection.query_one_raw(stmt).await?;
    row.map(|row| row.try_get_by_index(0))
        .transpose()
        .map(Option::flatten)
}
