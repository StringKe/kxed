use super::format::{ExportColumn, ExportFormat, ExportSession, ImportErrorRow, TemplateColumn};
use super::{Head, TransferFormats, TransferRequest, import, receipt};
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::{Condition, Language, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn request(query: Option<&str>) -> TransferRequest {
    TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: BTreeMap::new(),
        query: query.map(str::to_owned),
        language: Language::default(),
        csrf: "csrf-token".to_owned(),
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

#[derive(Clone, Default)]
struct ScopedImportRows {
    created: Arc<Mutex<Vec<Value>>>,
    blank: Option<Value>,
}

impl ResourceContract for ScopedImportRows {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Rows".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("title").label("Title"))
            .component(TextInput::make("profile.note").label("Profile Note"))
    }

    fn form_for(&self, scope: crate::fly::FormScope) -> Schema {
        match scope {
            crate::fly::FormScope::Import => Self::form()
                .component(TextInput::make("extra").label("Extra"))
                .component(
                    TextInput::make("vip_code")
                        .label("VIP Code")
                        .visible_when(Condition::field("title").eq("VIP")),
                )
                .component(TextInput::make("readonly_col").label("Readonly").readonly())
                .component(TextInput::make("disabled_col").label("Disabled").disabled())
                .component(
                    TextInput::make("locked_saved")
                        .label("Locked Saved")
                        .readonly()
                        .saved(true),
                )
                .component(TextInput::make("hidden_col").label("Hidden").visible(false))
                .component(TextInput::make("unsaved_col").label("Unsaved").saved(false))
                .component(TextInput::make("secret").label("Secret").password())
                .component(TextInput::make("items.0.name").label("Item Name")),
            _ => Self::form(),
        }
    }

    fn blank_form(&self) -> Value {
        self.blank
            .clone()
            .unwrap_or_else(|| json!({"locked_saved": "server-default"}))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("missing"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut created = self.created.lock().unwrap();
        created.push(data.clone());
        Ok(created.len() as u64)
    }
}

#[tokio::test]
async fn import_uses_import_scope_fields_and_nested_dot_paths() {
    let resource = ScopedImportRows::default();
    let routes = ResourceRoutes::new("/rows");
    let req = request(None);
    let head = Head::default();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let formats = TransferFormats::csv_only().with_export(CaptureTemplateFormat {
        captured: captured.clone(),
    });
    let page = import::Page {
        routes: &routes,
        request: &req,
        frame: None,
        head: &head,
        formats: &formats,
    };

    let template_req = request(Some("format=capture"));
    receipt::template(&resource, &routes, &template_req, &formats).expect("render template");
    let template_names: Vec<String> = captured
        .lock()
        .unwrap()
        .iter()
        .map(|col| col.name.clone())
        .collect();
    assert_eq!(
        template_names,
        vec!["title", "profile.note", "extra", "vip_code"]
    );

    let form_html = crate::fly::strip_kx_anchors(&import::form(&resource, &page));
    assert!(
        form_html.contains("title, profile.note, extra, vip_code"),
        "{form_html}"
    );
    for forbidden in [
        "readonly_col",
        "disabled_col",
        "locked_saved",
        "hidden_col",
        "unsaved_col",
        "secret",
        "items.0.name",
    ] {
        assert!(
            !form_html.contains(forbidden),
            "unexpected {forbidden} in {form_html}"
        );
    }

    let csv = b"title,extra,profile.note\nFirst,More,Text\n";
    let html = crate::fly::strip_kx_anchors(
        &import::run(&resource, &page, Some("rows.csv"), csv)
            .await
            .unwrap_or_else(|failure| panic!("status={}: {}", failure.status, failure.document)),
    );
    let actual = resource.created.lock().unwrap().clone();
    assert_eq!(
        actual,
        vec![json!({
            "title": "First",
            "extra": "More",
            "profile": { "note": "Text" },
            "locked_saved": "server-default",
        })],
        "{html}"
    );
    assert!(!html.contains("ignored"), "{html}");
}

#[tokio::test]
async fn import_excludes_readonly_disabled_hidden_and_unknown_columns() {
    let resource = ScopedImportRows::default();
    let routes = ResourceRoutes::new("/rows");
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

    let csv = b"title,readonly_col,disabled_col,locked_saved,hidden_col,unsaved_col,secret,items.0.name,unknown_col\nFirst,r,d,spoofed,h,u,pw,x,unk\n";
    let html = crate::fly::strip_kx_anchors(
        &import::run(&resource, &page, Some("rows.csv"), csv)
            .await
            .unwrap_or_else(|failure| panic!("status={}: {}", failure.status, failure.document)),
    );
    let created = std::mem::take(&mut *resource.created.lock().unwrap());
    assert_eq!(
        created,
        vec![json!({
            "title": "First",
            "locked_saved": "server-default",
        })],
        "{html}"
    );
    for ignored in [
        "readonly_col",
        "disabled_col",
        "locked_saved",
        "hidden_col",
        "unsaved_col",
        "secret",
        "items.0.name",
        "unknown_col",
    ] {
        assert!(html.contains(ignored), "expected {ignored} in {html}");
    }

    for only_non_writable in [
        &b"readonly_col\nval\n"[..],
        &b"locked_saved\nspoofed\n"[..],
        &b"items.0.name\nval\n"[..],
    ] {
        let err = import::run(&resource, &page, Some("rows.csv"), only_non_writable)
            .await
            .expect_err("non-writable columns alone must be rejected");
        assert_eq!(err.status, 422);
    }
    assert!(resource.created.lock().unwrap().is_empty());
}

#[derive(Clone, Default)]
struct ConflictingPathRows {
    created: Arc<Mutex<Vec<Value>>>,
}

impl ResourceContract for ConflictingPathRows {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Conflict".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("profile").label("Profile"))
            .component(TextInput::make("profile.note").label("Profile Note"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("missing"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut created = self.created.lock().unwrap();
        created.push(data.clone());
        Ok(created.len() as u64)
    }
}

#[tokio::test]
async fn import_rejects_unrepresentable_paths_conflicts_and_dropped_columns() {
    let routes = ResourceRoutes::new("/rows");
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

    let conflict_blank = ScopedImportRows {
        created: Arc::new(Mutex::new(Vec::new())),
        blank: Some(json!({"profile": "scalar", "locked_saved": "server-default"})),
    };
    let html = crate::fly::strip_kx_anchors(
        &import::run(
            &conflict_blank,
            &page,
            Some("rows.csv"),
            b"title,profile.note\nFirst,Text\n",
        )
        .await
        .unwrap_or_else(|failure| panic!("status={}: {}", failure.status, failure.document)),
    );
    assert!(conflict_blank.created.lock().unwrap().is_empty(), "{html}");
    assert!(html.contains("1 row was not imported"), "{html}");
    assert!(html.contains("profile.note"), "{html}");

    let conflicting = ConflictingPathRows::default();
    let err = import::run(
        &conflicting,
        &page,
        Some("rows.csv"),
        b"profile,profile.note\nflat,nested\n",
    )
    .await
    .expect_err("conflicting path columns must be rejected");
    assert_eq!(err.status, 422);
    assert!(conflicting.created.lock().unwrap().is_empty());

    let resource = ScopedImportRows::default();
    let err = import::run(&resource, &page, Some("rows.csv"), b"title,Title\nA,B\n")
        .await
        .expect_err("duplicate mapped columns must be rejected");
    assert_eq!(err.status, 422);
    assert!(resource.created.lock().unwrap().is_empty());

    let csv = b"title,vip_code\nVIP,CODE-1\nNormal,\nNormal,CODE-2\n";
    let html = crate::fly::strip_kx_anchors(
        &import::run(&resource, &page, Some("rows.csv"), csv)
            .await
            .unwrap_or_else(|failure| panic!("status={}: {}", failure.status, failure.document)),
    );
    let created = resource.created.lock().unwrap().clone();
    assert_eq!(
        created,
        vec![
            json!({
                "title": "VIP",
                "vip_code": "CODE-1",
                "locked_saved": "server-default",
            }),
            json!({
                "title": "Normal",
                "locked_saved": "server-default",
            }),
            json!({
                "title": "Normal",
                "locked_saved": "server-default",
            }),
        ],
        "{html}"
    );
    assert!(html.contains("3 records imported"), "{html}");
    assert!(
        html.contains("Row 4: uploaded values for restricted columns were not adopted: vip_code"),
        "{html}"
    );
}
