mod async_streaming;

use bytes::Bytes;
use kxed_core::audit::{current_actor, Actor};
use kxed_core::TenantId;
use kxed_plugins::notify::{Notification, Recipient};
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient};
use kxed_plugins::seaorm::sea_orm::entity::prelude::*;
use kxed_plugins::seaorm::sea_orm::{ActiveValue, ConnectionTrait, Database, DatabaseTransaction};
use kxed_plugins::spreadsheet::{
    AsyncExportRequest, AsyncImportRequest, AsyncSpreadsheetRunner, BatchApplyOutcome, CellValue,
    ColumnSpec, CursorPage, ExportOptions, FieldIssue, ImportMode, ImportOptions, MappedRow,
    SeaOrmImportCtx, SeaOrmImportStrategy, SeaOrmImporter, SeaOrmRowBinder, SpreadsheetConfig,
    SpreadsheetJobNotification, SpreadsheetJobProgress, TabularFormat, TabularReadOptions,
    TabularReader, TabularSchema,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

mod product {
    use kxed_plugins::seaorm::sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "products")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub code: String,
        pub title: String,
        pub updated_by: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct ProductRow {
    code: String,
    title: String,
}

struct ProductBinder;

impl SeaOrmRowBinder<product::Entity, ProductRow> for ProductBinder {
    fn build_insert(
        &self,
        item: &ProductRow,
        tenant: Option<&TenantId>,
    ) -> Result<product::ActiveModel, String> {
        let tenant = tenant
            .map(TenantId::as_str)
            .ok_or_else(|| "tenant is required".to_owned())?;
        let current = current_actor();
        let actor = format!(
            "{}:{}",
            current.actor_type(),
            current.id().unwrap_or("system")
        );
        Ok(product::ActiveModel {
            id: ActiveValue::NotSet,
            tenant_id: ActiveValue::Set(tenant.to_owned()),
            code: ActiveValue::Set(item.code.clone()),
            title: ActiveValue::Set(item.title.clone()),
            updated_by: ActiveValue::Set(actor),
        })
    }

    fn find_existing<'a>(
        &'a self,
        txn: &'a DatabaseTransaction,
        item: &'a ProductRow,
        tenant: Option<&'a TenantId>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<product::Model>, DbErr>> + Send + 'a>> {
        let code = item.code.clone();
        let tenant = tenant.map(|t| t.as_str().to_owned()).unwrap_or_default();
        Box::pin(async move {
            product::Entity::find()
                .filter(product::Column::TenantId.eq(tenant))
                .filter(product::Column::Code.eq(code))
                .one(txn)
                .await
        })
    }

    fn build_update(
        &self,
        existing: product::Model,
        item: &ProductRow,
        _tenant: Option<&TenantId>,
    ) -> Result<product::ActiveModel, String> {
        let current = current_actor();
        let actor = format!(
            "{}:{}",
            current.actor_type(),
            current.id().unwrap_or("system")
        );
        let mut active: product::ActiveModel = existing.into();
        active.title = ActiveValue::Set(item.title.clone());
        active.updated_by = ActiveValue::Set(actor);
        Ok(active)
    }
}

fn product_schema() -> TabularSchema {
    TabularSchema::new("Products")
        .column(ColumnSpec::new("code", "Code").required())
        .column(ColumnSpec::new("title", "Title").required())
}

fn map_product(row: &MappedRow<'_>) -> Result<ProductRow, Vec<FieldIssue>> {
    let code = row.required_text("code").map_err(|e| vec![e])?;
    let title = row.required_text("title").map_err(|e| vec![e])?;
    Ok(ProductRow { code, title })
}

async fn open_sqlite() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE products (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tenant_id TEXT NOT NULL,
            code TEXT NOT NULL,
            title TEXT NOT NULL,
            updated_by TEXT NOT NULL,
            UNIQUE(tenant_id, code)
        )",
    )
    .await
    .unwrap();
    db
}

#[tokio::test]
async fn seaorm_importer_all_or_nothing_rolls_back_entire_transaction_on_failure() {
    let db = open_sqlite().await;
    let ctx = SeaOrmImportCtx::new()
        .with_tenant(TenantId::trusted("acme").unwrap())
        .with_actor(Actor::new("admin", "42").unwrap());
    let importer = SeaOrmImporter::<product::Entity>::new(db.clone(), product_schema())
        .with_options(ImportOptions::default().with_mode(ImportMode::AllOrNothing))
        .with_strategy(SeaOrmImportStrategy::InsertOnly)
        .with_ctx(ctx);

    let csv = "code,title\nP-1,First\nP-1,Duplicate\n";
    let report = importer
        .import_bytes(
            Some("products.csv"),
            csv.as_bytes(),
            &map_product,
            &ProductBinder,
        )
        .await
        .unwrap();
    assert!(report.rolled_back);
    assert_eq!(report.succeeded_rows, 0);
    assert_eq!(report.failed_rows, 1);

    let remaining = product::Entity::find().all(&db).await.unwrap();
    assert!(remaining.is_empty());
}

#[tokio::test]
async fn seaorm_importer_partial_commit_supports_insert_upsert_update_and_tenant_isolation() {
    let db = open_sqlite().await;
    let acme = SeaOrmImportCtx::new()
        .with_tenant(TenantId::trusted("acme").unwrap())
        .with_actor(Actor::new("admin", "alice").unwrap());

    let insert_importer = SeaOrmImporter::<product::Entity>::new(db.clone(), product_schema())
        .with_options(
            ImportOptions::default()
                .with_mode(ImportMode::PartialCommit)
                .with_batch_size(2),
        )
        .with_strategy(SeaOrmImportStrategy::InsertOnly)
        .with_ctx(acme.clone());

    let csv = "code,title\nP-1,Alpha\nP-2,Beta\nP-1,Dup\n";
    let inserted = insert_importer
        .import_bytes(
            Some("insert.csv"),
            csv.as_bytes(),
            &map_product,
            &ProductBinder,
        )
        .await
        .unwrap();
    assert!(!inserted.rolled_back);
    assert_eq!(inserted.succeeded_rows, 2);
    assert_eq!(inserted.failed_rows, 1);

    let upsert_importer = SeaOrmImporter::<product::Entity>::new(db.clone(), product_schema())
        .with_strategy(SeaOrmImportStrategy::Upsert)
        .with_ctx(acme.clone());
    let upserted = upsert_importer
        .import_bytes(
            Some("upsert.csv"),
            b"code,title\nP-1,Alpha v2\nP-3,Gamma\n",
            &map_product,
            &ProductBinder,
        )
        .await
        .unwrap();
    assert_eq!(upserted.succeeded_rows, 2);
    assert_eq!(upserted.failed_rows, 0);

    let globex = SeaOrmImportCtx::new()
        .with_tenant(TenantId::trusted("globex").unwrap())
        .with_actor(Actor::new("admin", "bob").unwrap());
    let update_only = SeaOrmImporter::<product::Entity>::new(db.clone(), product_schema())
        .with_strategy(SeaOrmImportStrategy::UpdateOnly)
        .with_ctx(globex);
    let cross_tenant = update_only
        .import_bytes(
            Some("update.csv"),
            b"code,title\nP-1,Hijack\n",
            &map_product,
            &ProductBinder,
        )
        .await
        .unwrap();
    assert_eq!(cross_tenant.succeeded_rows, 0);
    assert_eq!(cross_tenant.failed_rows, 1);

    let rows = product::Entity::find().all(&db).await.unwrap();
    assert_eq!(rows.len(), 3);
    let p1 = rows.iter().find(|row| row.code == "P-1").unwrap();
    assert_eq!(p1.tenant_id, "acme");
    assert_eq!(p1.title, "Alpha v2");
    assert_eq!(p1.updated_by, "admin:alice");
}

#[tokio::test]
async fn async_spreadsheet_runner_stages_imports_exports_and_builds_notifications() {
    let store = ObjectStoreClient::memory();
    let config = SpreadsheetConfig::default();
    let runner = AsyncSpreadsheetRunner::new(store.clone(), config);
    let schema = product_schema();

    let source_path = runner
        .stage_source_file(
            "imports",
            "job-1",
            "batch.csv",
            Bytes::from_static(b"code,title\nP-1,One\nP-2,\nP-3,Three\n"),
        )
        .await
        .unwrap();
    let import_req = AsyncImportRequest {
        job_id: "job-1".to_owned(),
        source_key: source_path.to_string(),
        filename: "batch.csv".to_owned(),
        format: TabularFormat::Csv,
        mode: ImportMode::PartialCommit,
        receipt_prefix: "receipts".to_owned(),
        tenant: Some("acme".to_owned()),
        actor_id: Some("alice".to_owned()),
    };
    let seen_progress = Arc::new(Mutex::new(Vec::<SpreadsheetJobProgress>::new()));
    let capture = seen_progress.clone();
    let import_outcome = runner
        .execute_import(
            &import_req,
            &schema,
            &ImportOptions::default().with_batch_size(1),
            &map_product,
            |chunk| async move {
                Ok(BatchApplyOutcome {
                    succeeded: chunk.len(),
                    errors: Vec::new(),
                })
            },
            move |progress| capture.lock().unwrap().push(progress),
        )
        .await
        .unwrap();
    assert_eq!(import_outcome.total_rows, 3);
    assert_eq!(import_outcome.succeeded_rows, 2);
    assert_eq!(import_outcome.failed_rows, 1);
    let receipt_key = import_outcome.receipt_key.as_ref().unwrap();
    let receipt_bytes = store
        .get(&ObjectPath::from(receipt_key.as_str()))
        .await
        .unwrap();
    assert!(std::str::from_utf8(&receipt_bytes).unwrap().contains("P-2"));
    assert_eq!(
        seen_progress.lock().unwrap().last().unwrap().succeeded_rows,
        2
    );

    let export_req = AsyncExportRequest {
        job_id: "job-2".to_owned(),
        filename: "products.xlsx".to_owned(),
        format: TabularFormat::Xlsx,
        output_key: "exports/job-2/products.xlsx".to_owned(),
        tenant: Some("acme".to_owned()),
        actor_id: Some("alice".to_owned()),
    };
    let export_outcome = runner
        .execute_export(
            &export_req,
            ExportOptions::default()
                .with_format(TabularFormat::Xlsx)
                .with_page_size(2),
            schema,
            None,
            |cursor, _| async move {
                if cursor.is_some() {
                    return Ok(CursorPage::default());
                }
                Ok(CursorPage {
                    items: vec![("P-1", "One"), ("P-3", "Three")],
                    next_cursor: None,
                })
            },
            |(code, title)| {
                vec![
                    CellValue::Text((*code).to_owned()),
                    CellValue::Text((*title).to_owned()),
                ]
            },
        )
        .await
        .unwrap();
    assert_eq!(export_outcome.row_count, 2);
    let saved = store
        .get(&ObjectPath::from(export_outcome.output_key.as_str()))
        .await
        .unwrap();
    let parsed =
        TabularReader::read_bytes(Some("products.xlsx"), &saved, TabularReadOptions::default())
            .unwrap();
    assert_eq!(parsed.rows.len(), 2);

    let note = SpreadsheetJobNotification::export_ready(&export_outcome, "产品导出完成")
        .with_channel("email");
    let recipient = Recipient::entity("user", "alice");
    let via = note.via(&recipient);
    assert!(via.has_database());
    assert_eq!(note.to_database()["job_id"], "job-2");
}
