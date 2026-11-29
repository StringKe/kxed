use super::{SeaOrmImportCtx, SeaOrmImportStrategy, SeaOrmRowBinder};
use crate::seaorm::sea_orm::{
    ActiveModelTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, IntoActiveModel,
    TransactionTrait,
};
use crate::spreadsheet::import::{issues_to_error, ImportedRow};
use crate::spreadsheet::{
    ImportMode, ImportOptions, ImportReport, ImportRowError, MappedRow, RowMapper,
    SpreadsheetError, TabularReader, TabularSchema,
};
use kxed_core::audit::within_actor;
use std::marker::PhantomData;

/// 基于 SeaORM 的强类型批量表格导入器：支持 `InsertOnly`/`Upsert`/`UpdateOnly`、双事务模式与租户/审计上下文透传。
pub struct SeaOrmImporter<E: EntityTrait> {
    db: DatabaseConnection,
    schema: TabularSchema,
    options: ImportOptions,
    strategy: SeaOrmImportStrategy,
    import_ctx: SeaOrmImportCtx,
    _entity: PhantomData<E>,
}

impl<E> SeaOrmImporter<E>
where
    E: EntityTrait,
    E::Model: IntoActiveModel<E::ActiveModel> + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Send,
{
    pub fn new(db: DatabaseConnection, schema: TabularSchema) -> Self {
        Self {
            db,
            schema,
            options: ImportOptions::default(),
            strategy: SeaOrmImportStrategy::InsertOnly,
            import_ctx: SeaOrmImportCtx::default(),
            _entity: PhantomData,
        }
    }

    pub fn with_options(mut self, options: ImportOptions) -> Self {
        self.options = options;
        self
    }

    pub fn with_strategy(mut self, strategy: SeaOrmImportStrategy) -> Self {
        self.strategy = strategy;
        self
    }

    pub fn with_ctx(mut self, import_ctx: SeaOrmImportCtx) -> Self {
        self.import_ctx = import_ctx;
        self
    }

    /// 执行全链路强类型导入，自动透传租户与 `within_actor` 审计上下文。
    pub async fn import_bytes<T, M, B>(
        &self,
        filename: Option<&str>,
        bytes: &[u8],
        mapper: &M,
        binder: &B,
    ) -> Result<ImportReport, SpreadsheetError>
    where
        T: Send + Sync,
        M: RowMapper<T> + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        if let Some(actor) = self.import_ctx.actor.clone() {
            within_actor(actor, self.execute_import(filename, bytes, mapper, binder)).await
        } else {
            self.execute_import(filename, bytes, mapper, binder).await
        }
    }

    async fn execute_import<T, M, B>(
        &self,
        filename: Option<&str>,
        bytes: &[u8],
        mapper: &M,
        binder: &B,
    ) -> Result<ImportReport, SpreadsheetError>
    where
        T: Send + Sync,
        M: RowMapper<T> + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        let sheet = TabularReader::read_bytes(filename, bytes, self.options.read_options())?;
        let resolution = self.schema.resolve_headers(&sheet.headers)?;
        let total_rows = sheet.rows.len();
        let mut valid = Vec::with_capacity(total_rows);
        let mut errors = Vec::new();
        for raw in &sheet.rows {
            let mapped = MappedRow::new(raw, &resolution);
            match mapper.map_row(&mapped) {
                Ok(value) => valid.push(ImportedRow {
                    line: raw.line,
                    value,
                    raw_values: raw.to_text_cells(),
                }),
                Err(issues) => errors.push(issues_to_error(raw.line, raw.to_text_cells(), issues)),
            }
        }
        if self.options.mode == ImportMode::AllOrNothing && !errors.is_empty() {
            return Ok(ImportReport {
                total_rows,
                succeeded_rows: 0,
                failed_rows: errors.len(),
                rolled_back: true,
                ignored_columns: resolution.ignored,
                headers: sheet.headers,
                errors,
            });
        }
        let (succeeded_rows, rolled_back, db_errors) = match self.options.mode {
            ImportMode::AllOrNothing => self.apply_all_or_nothing(&valid, binder).await?,
            ImportMode::PartialCommit => self.apply_partial_commit(&valid, binder).await?,
        };
        errors.extend(db_errors);
        Ok(ImportReport {
            total_rows,
            succeeded_rows,
            failed_rows: errors.len(),
            rolled_back,
            ignored_columns: resolution.ignored,
            headers: sheet.headers,
            errors,
        })
    }

    async fn apply_all_or_nothing<T, B>(
        &self,
        rows: &[ImportedRow<T>],
        binder: &B,
    ) -> Result<(usize, bool, Vec<ImportRowError>), SpreadsheetError>
    where
        T: Send + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        if rows.is_empty() {
            return Ok((0, false, Vec::new()));
        }
        let txn = self
            .db
            .begin()
            .await
            .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
        for row in rows {
            if let Err(message) = self.apply_single_row(&txn, &row.value, binder).await {
                let _ = txn.rollback().await;
                return Ok((
                    0,
                    true,
                    vec![ImportRowError {
                        line: row.line,
                        field: None,
                        message,
                        raw_values: row.raw_values.clone(),
                    }],
                ));
            }
        }
        txn.commit()
            .await
            .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
        Ok((rows.len(), false, Vec::new()))
    }

    async fn apply_partial_commit<T, B>(
        &self,
        rows: &[ImportedRow<T>],
        binder: &B,
    ) -> Result<(usize, bool, Vec<ImportRowError>), SpreadsheetError>
    where
        T: Send + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        let mut succeeded = 0_usize;
        let mut errors = Vec::new();
        let chunk_size = self.options.batch_size.max(1);
        for chunk in rows.chunks(chunk_size) {
            if self.try_commit_chunk(chunk, binder).await? {
                succeeded += chunk.len();
                continue;
            }
            for row in chunk {
                let txn = self
                    .db
                    .begin()
                    .await
                    .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
                match self.apply_single_row(&txn, &row.value, binder).await {
                    Ok(()) => {
                        txn.commit()
                            .await
                            .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
                        succeeded += 1;
                    }
                    Err(message) => {
                        let _ = txn.rollback().await;
                        errors.push(ImportRowError {
                            line: row.line,
                            field: None,
                            message,
                            raw_values: row.raw_values.clone(),
                        });
                    }
                }
            }
        }
        Ok((succeeded, false, errors))
    }

    async fn try_commit_chunk<T, B>(
        &self,
        chunk: &[ImportedRow<T>],
        binder: &B,
    ) -> Result<bool, SpreadsheetError>
    where
        T: Send + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        let txn = self
            .db
            .begin()
            .await
            .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
        for row in chunk {
            if self
                .apply_single_row(&txn, &row.value, binder)
                .await
                .is_err()
            {
                let _ = txn.rollback().await;
                return Ok(false);
            }
        }
        txn.commit()
            .await
            .map_err(|error| SpreadsheetError::Database(error.to_string()))?;
        Ok(true)
    }

    async fn apply_single_row<T, B>(
        &self,
        txn: &DatabaseTransaction,
        item: &T,
        binder: &B,
    ) -> Result<(), String>
    where
        T: Send + Sync,
        B: SeaOrmRowBinder<E, T>,
    {
        let tenant = self.import_ctx.tenant.as_ref();
        match self.strategy {
            SeaOrmImportStrategy::InsertOnly => {
                let model = binder.build_insert(item, tenant)?;
                model
                    .insert(txn)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            SeaOrmImportStrategy::Upsert => {
                let existing = binder
                    .find_existing(txn, item, tenant)
                    .await
                    .map_err(|error| error.to_string())?;
                match existing {
                    Some(record) => {
                        let updated = binder.build_update(record, item, tenant)?;
                        updated
                            .update(txn)
                            .await
                            .map(|_| ())
                            .map_err(|error| error.to_string())
                    }
                    None => {
                        let model = binder.build_insert(item, tenant)?;
                        model
                            .insert(txn)
                            .await
                            .map(|_| ())
                            .map_err(|error| error.to_string())
                    }
                }
            }
            SeaOrmImportStrategy::UpdateOnly => {
                let existing = binder
                    .find_existing(txn, item, tenant)
                    .await
                    .map_err(|error| error.to_string())?;
                let Some(record) = existing else {
                    return Err("target record not found for update".to_owned());
                };
                let updated = binder.build_update(record, item, tenant)?;
                updated
                    .update(txn)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
        }
    }
}
