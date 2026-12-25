use super::format::{ExportColumn, ExportFormat, ExportSession, ImportErrorRow, TemplateColumn};
use super::{Head, TransferFormats, TransferRequest, import, receipt};
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::{Language, RecordPage, Rule, Schema, TableQuery, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct DefaultedItems {
    created: Arc<Mutex<Vec<Value>>>,
}

impl ResourceContract for DefaultedItems {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Item".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title").label("Title").required())
            .component(TextInput::make("code").label("Code").rule(Rule::required()))
            .component(TextInput::make("currency").label("Currency"))
            .component(
                TextInput::make("tax_id")
                    .label("Tax ID")
                    .rule(Rule::required_if_equals("currency", "USD")),
            )
            .component(TextInput::make("region").label("Region").required_if(
                |ctx: &crate::sdui::ClosureCtx| ctx.get("currency") == Some(&json!("USD")),
            ))
            .component(
                TextInput::make("vat_id")
                    .label("VAT ID")
                    .rule(Rule::required_if_equals("currency", "EUR")),
            )
            .component(TextInput::make("note").label("Note"))
    }

    fn blank_form(&self) -> Value {
        json!({
            "currency": "USD",
            "note": "default-note",
        })
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::new()))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut created = self.created.lock().unwrap();
        created.push(data.clone());
        Ok(created.len() as u64)
    }
}

fn request(query: Option<&str>) -> TransferRequest {
    TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: BTreeMap::new(),
        query: query.map(str::to_owned),
        language: Language::default(),
        csrf: "csrf-token".to_owned(),
    }
}

/// P2-07：导入行从 `blank_form()` 起步，省略列保留默认值，显式列覆盖默认值。
#[tokio::test]
async fn import_merges_blank_form_defaults_and_lets_explicit_columns_override() {
    let resource = DefaultedItems::default();
    let routes = ResourceRoutes::new("/items");
    let req = request(None);
    let head = Head::default();
    let formats = TransferFormats::csv_only();
    let page = import::Page {
        routes: &routes,
        request: &req,
        frame: None,
        head: &head,
        formats: &formats,
    };

    for currency in [None, Some("USD"), Some("EUR")] {
        for mask in 0..16 {
            let mut columns = vec![("title", "Widget"), ("code", "W-1")];
            if let Some(value) = currency {
                columns.push(("currency", value));
            }
            for (bit, field) in [
                ("tax_id", "TAX-1"),
                ("region", "US-EAST"),
                ("vat_id", "EU-99"),
                ("note", "custom"),
            ]
            .into_iter()
            .enumerate()
            {
                if mask & (1 << bit) != 0 {
                    columns.push(field);
                }
            }
            let mut expected = json!({"currency":"USD","note":"default-note"});
            let (headers, values): (Vec<_>, Vec<_>) = columns.iter().copied().unzip();
            for (key, value) in columns {
                expected[key] = json!(value);
            }
            let valid = if currency == Some("EUR") {
                mask & 4 != 0
            } else {
                mask & 3 == 3
            };
            let csv = format!("{}\n{}\n", headers.join(","), values.join(","));
            let html = import::run(&resource, &page, Some("items.csv"), csv.as_bytes())
                .await
                .unwrap_or_else(|failure| {
                    panic!("import failed ({}): {}", failure.status, failure.document)
                });
            let created = std::mem::take(&mut *resource.created.lock().unwrap());
            if valid {
                assert!(html.contains("1 Item imported"), "{csv}");
                assert_eq!(created, [expected], "{csv}");
            } else {
                assert!(html.contains("1 row was not imported"), "{csv}");
                assert!(created.is_empty(), "{csv}");
            }
        }
    }
}

struct CaptureTemplateFormat {
    captured: Arc<Mutex<Vec<TemplateColumn>>>,
}

struct NoopSession;

impl ExportSession for NoopSession {
    fn write_rows(&mut self, _: Vec<Vec<String>>) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }

    fn finish(self: Box<Self>) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

impl ExportFormat for CaptureTemplateFormat {
    fn id(&self) -> &'static str {
        "capture"
    }

    fn label(&self) -> &'static str {
        "Capture"
    }

    fn extension(&self) -> &'static str {
        "cap"
    }

    fn content_type(&self) -> &'static str {
        "application/octet-stream"
    }

    fn begin(
        &self,
        _: &str,
        _: &[ExportColumn],
    ) -> Result<(Vec<u8>, Box<dyn ExportSession>), String> {
        Ok((Vec::new(), Box::new(NoopSession)))
    }

    fn render_template(&self, _: &str, columns: &[TemplateColumn]) -> Result<Vec<u8>, String> {
        *self.captured.lock().unwrap() = columns.to_vec();
        Ok(b"ok".to_vec())
    }

    fn render_error_receipt(
        &self,
        _: &str,
        _: &[String],
        _: &[ImportErrorRow],
    ) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

/// P2-07：模板生成按表单字段必填声明填充 `TemplateColumn::required`，区分必填列与选填列。
#[test]
fn template_columns_reflect_required_and_optional_form_fields() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let formats = TransferFormats::csv_only().with_export(CaptureTemplateFormat {
        captured: captured.clone(),
    });
    let routes = ResourceRoutes::new("/items");
    let req = request(Some("format=capture"));

    let resource = DefaultedItems::default();
    receipt::template(&resource, &routes, &req, &formats).expect("render template");
    let columns = captured.lock().unwrap().clone();
    let pairs: Vec<(&str, bool)> = columns
        .iter()
        .map(|col| (col.name.as_str(), col.required))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("title", true),
            ("code", true),
            ("currency", false),
            ("tax_id", true),
            ("region", true),
            ("vat_id", false),
            ("note", false),
        ]
    );
}

#[derive(Clone)]
struct LabeledProducts;

impl ResourceContract for LabeledProducts {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Product".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title").label("商品名称"))
            .component(TextInput::make("price").label("单价"))
    }

    fn table(state: &crate::sdui::TableState) -> crate::sdui::Table {
        crate::sdui::Table::make(state)
            .column(
                crate::sdui::TextColumn::make("title")
                    .label("商品名称")
                    .sortable(),
            )
            .column(crate::sdui::TextColumn::make("price").label("单价"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(vec![crate::sdui::Record::new(
            "1",
            json!({"id": 1, "title": "咖啡", "price": "32"}),
        )]))
    }
}

#[tokio::test]
async fn csv_export_preserves_chinese_column_labels_and_falls_back_when_empty() {
    use super::format::CsvExportFormat;
    use futures_util::StreamExt;

    let download = super::export::run(
        Arc::new(LabeledProducts),
        LabeledProducts::routes(),
        &request(None),
        &TransferFormats::csv_only(),
    )
    .await
    .expect("export products");
    let bytes: Vec<u8> = download
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect::<Vec<_>>()
        .await
        .concat();
    let csv = String::from_utf8(bytes).expect("utf8 csv");
    assert_eq!(csv, "\u{feff}商品名称,单价\n咖啡,32\n");

    for label in ["商品名称", "Unit cost", "单价", "価格"] {
        for blank in ["", "   ", "\t", "\u{3000}"] {
            let (header, _) = CsvExportFormat
                .begin(
                    "items",
                    &[
                        ExportColumn {
                            name: "title".to_owned(),
                            label: label.to_owned(),
                        },
                        ExportColumn {
                            name: "sku".to_owned(),
                            label: blank.to_owned(),
                        },
                    ],
                )
                .expect("begin csv");
            assert_eq!(
                String::from_utf8(header).unwrap(),
                format!("\u{feff}{label},sku\n")
            );
        }
    }
}

#[test]
fn transfer_single_and_framed_documents_include_dir_favicon_title_suffix_and_meta() {
    use crate::{HeadTag, Layout, Locale};

    let layout = Layout::new()
        .with_favicon("/assets/brand.svg")
        .with_title_suffix("Acme Ops")
        .with_head(|head| {
            head.push(HeadTag::meta_name("x-app-env", "staging"));
        });
    let head = Head {
        layout: Some(layout),
        tags: std::sync::Arc::from([]),
    };
    for (locale, dir) in [("ar", "rtl"), ("en", "ltr"), ("zh-CN", "ltr")] {
        let language = Language::new(Locale::parse(locale).unwrap(), None);
        let single_html = super::document::page(
            &language,
            "Import",
            None,
            &head,
            vec![super::document::RenderedBlock::text("body")],
        );
        assert!(
            single_html.contains(&format!("<html dir=\"{dir}\" lang=\"{locale}\">")),
            "{single_html}"
        );
        assert!(
            single_html.contains("<title>Import · Acme Ops</title>"),
            "{single_html}"
        );
        assert!(
            single_html.contains("href=\"/assets/brand.svg\"")
                && single_html.contains("rel=\"icon\""),
            "{single_html}"
        );
        assert!(
            single_html.contains("name=\"x-app-env\"")
                && single_html.contains("content=\"staging\""),
            "{single_html}"
        );
    }
}
