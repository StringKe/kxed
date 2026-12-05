mod support;

use axum::http::StatusCode;
use kxed_plugins::spreadsheet::{
    CellValue, ColumnSpec, TabularFormat, TabularReadOptions, TabularReader, TabularSchema,
    TabularWriteOptions, TabularWriter,
};
use std::sync::{Arc, Mutex};
use support::{boot_signed_in, extract_hidden_input, Items};

#[tokio::test]
async fn fly_panel_supports_pluggable_csv_and_xlsx_export_with_rbac_tenant_and_audit() {
    let items = Items(Arc::new(Mutex::new(vec![
        ("Visible".to_owned(), true),
        ("Secret".to_owned(), false),
        ("=SUM(A1)".to_owned(), true),
    ])));
    let (mut running, mut browser) = boot_signed_in(&items).await;

    let csv = browser.get("/t/acme/items/export?format=csv").await;
    assert_eq!(csv.status, StatusCode::OK);
    assert_eq!(csv.content_type, "text/csv; charset=utf-8");
    assert_eq!(csv.text(), "\u{feff}Title\nVisible\n'=SUM(A1)\n");

    let xlsx = browser.get("/t/acme/items/export?format=xlsx").await;
    assert_eq!(xlsx.status, StatusCode::OK);
    assert_eq!(xlsx.content_type, TabularFormat::Xlsx.content_type());
    let parsed = TabularReader::read_bytes(
        Some("items.xlsx"),
        &xlsx.body,
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(parsed.headers, vec!["title"]);
    assert_eq!(parsed.rows.len(), 2);
    assert_eq!(parsed.rows[0].to_text_cells(), vec!["Visible"]);
    assert_eq!(parsed.rows[1].to_text_cells(), vec!["'=SUM(A1)"]);

    let unknown = browser.get("/t/acme/items/export?format=pdf").await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);

    let cross_tenant = browser.get("/t/globex/items/export?format=xlsx").await;
    assert_eq!(cross_tenant.status, StatusCode::FORBIDDEN);

    let db = running
        .require_state::<kxed_plugins::seaorm::sea_orm::DatabaseConnection>()
        .unwrap();
    let audit_logs = kxed_plugins::seaorm::audit::records(&*db, "fly_export")
        .await
        .unwrap();
    assert_eq!(audit_logs.len(), 2);
    assert_eq!(audit_logs[0].changes["resource"], "t-acme-items");
    assert_eq!(audit_logs[0].changes["query"], "format=xlsx");
    assert_eq!(audit_logs[1].changes["resource"], "t-acme-items");
    assert_eq!(audit_logs[1].changes["query"], "format=csv");

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fly_panel_supports_xlsx_import_template_and_error_receipt_downloads() {
    let items = Items::default();
    let (mut running, mut browser) = boot_signed_in(&items).await;

    let page = browser.get("/t/acme/items/import").await;
    assert_eq!(page.status, StatusCode::OK);
    let page_html = page.text();
    assert!(page_html.contains(".xlsx"), "{page_html}");
    assert!(
        page_html.contains("/t/acme/items/import/template?format=xlsx"),
        "{page_html}"
    );
    let csrf = extract_hidden_input(&page_html, "csrf");

    let template = browser
        .get("/t/acme/items/import/template?format=xlsx")
        .await;
    assert_eq!(template.status, StatusCode::OK);
    assert_eq!(template.content_type, TabularFormat::Xlsx.content_type());
    let tpl_sheets = TabularReader::list_sheets(
        Some("template.xlsx"),
        &template.body,
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(tpl_sheets.len(), 2);
    let parsed_tpl = TabularReader::read_bytes(
        Some("template.xlsx"),
        &template.body,
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(parsed_tpl.headers, vec!["title *"]);

    let schema = TabularSchema::new("items").column(ColumnSpec::new("title", "title"));
    let mut writer =
        TabularWriter::new(TabularFormat::Xlsx, &schema, TabularWriteOptions::default()).unwrap();
    writer
        .write_row(&[CellValue::Text("First XLSX".to_owned())])
        .unwrap();
    writer
        .write_row(&[CellValue::Text("   ".to_owned())])
        .unwrap();
    writer
        .write_row(&[CellValue::Text("Second XLSX".to_owned())])
        .unwrap();
    let upload_bytes = writer.finish_bytes().unwrap();

    let imported = browser
        .post_file(
            "/t/acme/items/import",
            &csrf,
            "items.xlsx",
            TabularFormat::Xlsx.content_type(),
            &upload_bytes,
        )
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{}", imported.text());
    let result_html = imported.text();
    assert!(result_html.contains("2 records imported"), "{result_html}");
    assert!(
        result_html.contains("1 row was not imported"),
        "{result_html}"
    );
    assert!(
        result_html.contains("/t/acme/items/import/errors"),
        "{result_html}"
    );

    let stored: Vec<String> = items
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(title, _)| title.clone())
        .collect();
    assert_eq!(stored, vec!["First XLSX", "Second XLSX"]);

    let receipt_payload = extract_hidden_input(&result_html, "receipt");
    let forged = browser
        .post_form(
            "/t/acme/items/import/errors",
            &[
                ("csrf", "forged"),
                ("format", "xlsx"),
                ("receipt", &receipt_payload),
            ],
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);

    let receipt = browser
        .post_form(
            "/t/acme/items/import/errors",
            &[
                ("csrf", &csrf),
                ("format", "xlsx"),
                ("receipt", &receipt_payload),
            ],
        )
        .await;
    assert_eq!(receipt.status, StatusCode::OK);
    assert_eq!(receipt.content_type, TabularFormat::Xlsx.content_type());
    let parsed_receipt = TabularReader::read_bytes(
        Some("errors.xlsx"),
        &receipt.body,
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(parsed_receipt.headers, vec!["Row", "Error", "title"]);
    assert_eq!(parsed_receipt.rows.len(), 1);
    assert_eq!(parsed_receipt.rows[0].cells[0], CellValue::Integer(3));

    let bad_zip = browser
        .post_file(
            "/t/acme/items/import",
            &csrf,
            "bomb.xlsx",
            TabularFormat::Xlsx.content_type(),
            b"PK\x03\x04corrupted-zip-payload",
        )
        .await;
    assert_eq!(bad_zip.status, StatusCode::UNPROCESSABLE_ENTITY);

    let csv_import = browser
        .post_file(
            "/t/acme/items/import",
            &csrf,
            "extra.csv",
            "text/csv",
            b"title\nThird CSV\n",
        )
        .await;
    assert_eq!(csv_import.status, StatusCode::OK, "{}", csv_import.text());
    let stored_after: Vec<String> = items
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(title, _)| title.clone())
        .collect();
    assert_eq!(stored_after, vec!["First XLSX", "Second XLSX", "Third CSV"]);

    running.shutdown().await.unwrap();
}

#[test]
fn xlsx_fly_template_marks_required_columns_and_leaves_optional_unmarked() {
    use kxed_livecell::fly::resource::transfer::{ExportFormat, TemplateColumn};
    use kxed_plugins::spreadsheet::fly::XlsxExportFormat;

    let bytes = XlsxExportFormat::new()
        .render_template(
            "orders",
            &[
                TemplateColumn {
                    name: "title".to_owned(),
                    label: "Title".to_owned(),
                    required: true,
                },
                TemplateColumn {
                    name: "note".to_owned(),
                    label: "Note".to_owned(),
                    required: false,
                },
            ],
        )
        .expect("render xlsx template");
    let parsed = TabularReader::read_bytes(
        Some("orders-template.xlsx"),
        &bytes,
        TabularReadOptions::default(),
    )
    .expect("read xlsx template");
    assert_eq!(parsed.headers, vec!["title *", "note"]);
}
