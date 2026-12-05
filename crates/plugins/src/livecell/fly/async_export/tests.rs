use super::{
    AsyncExportAction, AsyncExportAuditEvent, AsyncExportRunner, AsyncExportStatus, FlyExportInbox,
    MemoryExportSink,
};
use kxed_livecell::fly::resource::transfer::TransferFormats;
#[cfg(feature = "spreadsheet")]
use kxed_livecell::fly::resource::transfer::{ExportColumn, ExportSheetPayload};
use kxed_livecell::fly::PanelNotificationSource;
use kxed_livecell::sdui::Viewer;
use std::sync::{Arc, Mutex};

fn test_viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject).with_tenant(tenant)
}

#[cfg(feature = "spreadsheet")]
#[tokio::test]
async fn async_multi_sheet_xlsx_export_notifies_operator_and_records_audit() {
    use crate::spreadsheet::{fly_transfer_formats, SpreadsheetConfig};

    let formats = fly_transfer_formats(&SpreadsheetConfig::default());
    let sink = Arc::new(MemoryExportSink::new("/admin/exports/download"));
    let inbox = Arc::new(FlyExportInbox::new());
    let audits = Arc::new(Mutex::new(Vec::<AsyncExportAuditEvent>::new()));
    let audits_ref = audits.clone();

    let runner = AsyncExportRunner::new(formats, sink.clone(), inbox.clone()).with_audit_hook(
        move |event| {
            audits_ref.lock().unwrap().push(event);
        },
    );

    let operator = test_viewer("op-42", "acme");
    let other_operator = test_viewer("op-99", "acme");
    let handle = runner.submit_sheets(
        &operator,
        "Orders",
        "xlsx",
        "orders-report.xlsx",
        Some("status=paid".to_owned()),
        || async {
            Ok(vec![
                ExportSheetPayload::new(
                    "Summary",
                    vec![
                        ExportColumn {
                            name: "metric".to_owned(),
                            label: "Metric".to_owned(),
                        },
                        ExportColumn {
                            name: "value".to_owned(),
                            label: "Value".to_owned(),
                        },
                    ],
                    vec![vec!["paid_orders".to_owned(), "2".to_owned()]],
                ),
                ExportSheetPayload::new(
                    "Orders",
                    vec![
                        ExportColumn {
                            name: "id".to_owned(),
                            label: "ID".to_owned(),
                        },
                        ExportColumn {
                            name: "customer".to_owned(),
                            label: "Customer".to_owned(),
                        },
                    ],
                    vec![
                        vec!["101".to_owned(), "Alice".to_owned()],
                        vec!["102".to_owned(), "Bob".to_owned()],
                    ],
                ),
            ])
        },
    );

    let finished = handle.wait().await.unwrap();
    let (object_key, download_url) = match &finished.status {
        AsyncExportStatus::Completed {
            row_count,
            byte_len,
            object_key,
            download_url,
        } => {
            assert_eq!(*row_count, 3);
            assert!(*byte_len > 200);
            (object_key.clone(), download_url.clone())
        }
        other => panic!("expected Completed, got {other:?}"),
    };

    let (content_type, bytes) = sink.get(&object_key).expect("stored xlsx bytes");
    assert_eq!(
        content_type,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    assert!(bytes.starts_with(b"PK\x03\x04"));

    assert_eq!(inbox.unread_count(&operator).await.unwrap(), 1);
    assert_eq!(inbox.unread_count(&other_operator).await.unwrap(), 0);

    let page = inbox.page(&operator, None, 10).await.unwrap();
    assert_eq!(page.notifications.len(), 1);
    let notice = &page.notifications[0];
    assert_eq!(notice.url.as_deref(), Some(download_url.as_str()));

    assert!(!inbox.mark_read(&other_operator, &notice.id).await.unwrap());
    assert!(inbox.mark_read(&operator, &notice.id).await.unwrap());
    assert_eq!(inbox.unread_count(&operator).await.unwrap(), 0);

    let recorded = audits.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert!(recorded[0].succeeded);
    assert_eq!(recorded[0].row_count, 3);
    assert_eq!(recorded[0].actor_id, "op-42");
    assert_eq!(recorded[0].tenant.as_deref(), Some("acme"));
    assert_eq!(
        recorded[0].download_url.as_deref(),
        Some(download_url.as_str())
    );
}

#[tokio::test]
async fn async_export_failure_notifies_operator_without_download_url() {
    let sink = Arc::new(MemoryExportSink::new("/exports"));
    let inbox = Arc::new(FlyExportInbox::new());
    let audits = Arc::new(Mutex::new(Vec::<AsyncExportAuditEvent>::new()));
    let audits_ref = audits.clone();

    let runner = AsyncExportRunner::new(TransferFormats::csv_only(), sink, inbox.clone())
        .with_audit_hook(move |event| {
            audits_ref.lock().unwrap().push(event);
        });

    let operator = test_viewer("op-7", "beta");
    let handle = runner.submit_sheets(
        &operator,
        "Invoices",
        "parquet",
        "invoices.parquet",
        None,
        || async { Ok(Vec::new()) },
    );

    let finished = handle.wait().await.unwrap();
    match &finished.status {
        AsyncExportStatus::Failed { error } => {
            assert!(error.contains("unsupported export format"));
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    let page = inbox.page(&operator, None, 10).await.unwrap();
    assert_eq!(page.notifications.len(), 1);
    assert!(page.notifications[0].url.is_none());

    {
        let recorded = audits.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(!recorded[0].succeeded);
        assert!(recorded[0].error.is_some());
    }

    let marked = inbox.mark_all_read(&operator).await.unwrap();
    assert_eq!(marked, 1);
}

#[test]
fn async_export_action_builders_produce_page_scoped_actions() {
    let default_action = AsyncExportAction::make();
    assert_eq!(default_action.name(), "async_export");

    let xlsx_action = AsyncExportAction::with_format("xlsx", "Export Excel (Async)");
    assert_eq!(xlsx_action.name(), "async_export-xlsx");
}
