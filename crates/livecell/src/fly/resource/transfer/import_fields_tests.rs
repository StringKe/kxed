use super::{Head, TransferFormats, TransferRequest, import};
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::{ClosureCtx, Condition, Language, Rule, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn request() -> TransferRequest {
    TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: BTreeMap::new(),
        query: None,
        language: Language::default(),
        csrf: "csrf-token".to_owned(),
    }
}

#[derive(Clone)]
struct CustomSchemaRows {
    schema: Schema,
    blank: Value,
    created: Arc<Mutex<Vec<Value>>>,
}

impl ResourceContract for CustomSchemaRows {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Rows".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn form_for(&self, _: crate::fly::FormScope) -> Schema {
        self.schema.clone()
    }

    fn blank_form(&self) -> Value {
        self.blank.clone()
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
async fn import_resolves_header_precedence_and_rejects_ambiguity_before_writing() {
    let routes = ResourceRoutes::new("/rows");
    let req = request();
    let head = Head::default();
    let formats = TransferFormats::csv_only();
    let page = import::Page {
        routes: &routes,
        request: &req,
        frame: None,
        head: &head,
        formats: &formats,
    };

    for schema in [
        Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("buyer").label("Partner"))
            .component(TextInput::make("seller").label("Partner")),
        Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("seller").label("Partner"))
            .component(TextInput::make("buyer").label("Partner")),
    ] {
        let rows = CustomSchemaRows {
            schema,
            blank: json!({}),
            created: Default::default(),
        };
        let err = import::run(&rows, &page, Some("a.csv"), b"title,Partner\nA,SHARED\n")
            .await
            .expect_err("ambiguous label must be rejected");
        assert_eq!(err.status, 422);
        assert!(err.document.contains("Partner"), "{}", err.document);
        assert!(rows.created.lock().unwrap().is_empty());
    }

    let case_rows = CustomSchemaRows {
        schema: Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("Code"))
            .component(TextInput::make("code")),
        blank: json!({}),
        created: Default::default(),
    };
    import::run(&case_rows, &page, Some("a.csv"), b"title,code\nA,EXACT\n")
        .await
        .unwrap_or_else(|e| panic!("exact match beats normalized: {} {}", e.status, e.document));
    assert_eq!(
        std::mem::take(&mut *case_rows.created.lock().unwrap()),
        vec![json!({"title": "A", "code": "EXACT"})]
    );
    import::run(
        &case_rows,
        &page,
        Some("a.csv"),
        b"title,Code,code\nA,ONE,TWO\n",
    )
    .await
    .unwrap_or_else(|e| panic!("both exact names allowed: {} {}", e.status, e.document));
    assert_eq!(
        std::mem::take(&mut *case_rows.created.lock().unwrap()),
        vec![json!({"title": "A", "Code": "ONE", "code": "TWO"})]
    );
    let err = import::run(&case_rows, &page, Some("a.csv"), b"title,CODE\nA,AMBIG\n")
        .await
        .expect_err("case-folded ambiguity must be rejected");
    assert_eq!(err.status, 422);
    assert!(err.document.contains("CODE"), "{}", err.document);
    assert!(case_rows.created.lock().unwrap().is_empty());

    for schema in [
        Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("meta").label("private_name"))
            .component(TextInput::make("private_name").readonly()),
        Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("private_name").readonly())
            .component(TextInput::make("meta").label("private_name")),
    ] {
        let rows = CustomSchemaRows {
            schema,
            blank: json!({}),
            created: Default::default(),
        };
        let err = import::run(
            &rows,
            &page,
            Some("a.csv"),
            b"title,private_name\nA,LOCKED\n",
        )
        .await
        .expect_err("restricted alias collision must be rejected");
        assert_eq!(err.status, 422);
        let body = err
            .document
            .split_once("<body")
            .map_or(err.document.as_str(), |(_, rest)| rest);
        assert!(body.contains("private_name"), "{body}");
        assert!(!body.contains("meta"), "{body}");
        assert!(rows.created.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn import_evaluates_conditional_restrictions_per_row_and_keeps_server_defaults() {
    let routes = ResourceRoutes::new("/rows");
    let req = request();
    let head = Head::default();
    let formats = TransferFormats::csv_only();
    let page = import::Page {
        routes: &routes,
        request: &req,
        frame: None,
        head: &head,
        formats: &formats,
    };

    for schema in [
        Schema::new()
            .component(TextInput::make("title").required())
            .component(
                TextInput::make("gated")
                    .readonly_if(|c: &ClosureCtx<'_>| {
                        c.get("title").and_then(Value::as_str) == Some("lock")
                    })
                    .saved(true),
            ),
        Schema::new()
            .component(TextInput::make("title").required())
            .component(
                TextInput::make("gated")
                    .disabled_if(|c: &ClosureCtx<'_>| {
                        c.get("title").and_then(Value::as_str) == Some("lock")
                    })
                    .saved(true),
            ),
        Schema::new()
            .component(TextInput::make("title").required())
            .component(
                TextInput::make("gated")
                    .visible_when(Condition::field("title").eq("enable"))
                    .saved(true),
            ),
    ] {
        let rows = CustomSchemaRows {
            schema,
            blank: json!({"gated": "SERVER_DEFAULT"}),
            created: Default::default(),
        };
        let html = crate::fly::strip_kx_anchors(
            &import::run(
                &rows,
                &page,
                Some("a.csv"),
                b"title,gated\nenable,OK\nlock,Changed\n",
            )
            .await
            .unwrap_or_else(|e| panic!("conditional restricted row: {} {}", e.status, e.document)),
        );
        assert_eq!(
            *rows.created.lock().unwrap(),
            vec![
                json!({"title": "enable", "gated": "OK"}),
                json!({"title": "lock", "gated": "SERVER_DEFAULT"}),
            ]
        );
        assert!(
            html.contains("Row 3: uploaded values for restricted columns were not adopted: gated"),
            "{html}"
        );
    }

    let visible_closure = CustomSchemaRows {
        schema: Schema::new()
            .component(TextInput::make("title").required())
            .component(TextInput::make("gated").visible(|c: &ClosureCtx<'_>| {
                c.get("title").and_then(Value::as_str) == Some("enable")
            })),
        blank: json!({"gated": "SERVER_DEFAULT"}),
        created: Default::default(),
    };
    let html = crate::fly::strip_kx_anchors(
        &import::run(
            &visible_closure,
            &page,
            Some("a.csv"),
            b"title,gated\nenable,OK\nlock,NO\n",
        )
        .await
        .unwrap_or_else(|e| panic!("dynamic visible closure: {} {}", e.status, e.document)),
    );
    assert_eq!(
        *visible_closure.created.lock().unwrap(),
        vec![
            json!({"title": "enable", "gated": "OK"}),
            json!({"title": "lock"}),
        ]
    );
    assert!(
        html.contains("Row 3: uploaded values for restricted columns were not adopted: gated"),
        "{html}"
    );
}

#[tokio::test]
async fn unadopted_restricted_columns_behave_as_absent_for_conditions_values_and_validation() {
    let routes = ResourceRoutes::new("/rows");
    let req = request();
    let head = Head::default();
    let formats = TransferFormats::csv_only();
    let page = import::Page {
        routes: &routes,
        request: &req,
        frame: None,
        head: &head,
        formats: &formats,
    };

    let dependent = CustomSchemaRows {
        schema: Schema::new()
            .component(TextInput::make("title").required())
            .component(
                TextInput::make("profile.note").visible(|c: &ClosureCtx<'_>| {
                    c.get("gated").and_then(Value::as_str) == Some("SERVER_DEFAULT")
                }),
            )
            .component(
                TextInput::make("gated")
                    .readonly_if(|c: &ClosureCtx<'_>| {
                        c.get("title").and_then(Value::as_str) == Some("lock")
                    })
                    .rule(Rule::min_length(4))
                    .saved(true),
            )
            .component(TextInput::make("reason").rule(Rule::required_if_equals("gated", "Changed")))
            .component(
                TextInput::make("derived")
                    .dehydrate_state_using(|c: &ClosureCtx<'_>| {
                        let g = c.get("gated").and_then(Value::as_str).unwrap_or("");
                        Value::String(format!("from:{g}"))
                    })
                    .saved(true),
            ),
        blank: json!({"gated": "SERVER_DEFAULT"}),
        created: Default::default(),
    };

    for (name, csv, expected_row, expected_receipt, forbidden_receipt) in [
        (
            "control",
            "title,profile.note\nlock,Memo\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            None,
            Some("restricted columns were not adopted"),
        ),
        (
            "locked",
            "title,profile.note,gated\nlock,Memo,Changed\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            Some("Row 2: uploaded values for restricted columns were not adopted: gated"),
            Some("profile.note"),
        ),
        (
            "locked_short_invalid",
            "title,profile.note,gated\nlock,Memo,x\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            Some("Row 2: uploaded values for restricted columns were not adopted: gated"),
            Some("profile.note"),
        ),
        (
            "locked_rev",
            "title,gated,profile.note\nlock,Changed,Memo\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            Some("Row 2: uploaded values for restricted columns were not adopted: gated"),
            Some("profile.note"),
        ),
        (
            "blank",
            "title,profile.note,gated\nlock,Memo,\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            None,
            Some("restricted columns were not adopted"),
        ),
        (
            "explicit_default",
            "title,profile.note,gated\nlock,Memo,SERVER_DEFAULT\n",
            json!({"title": "lock", "profile": {"note": "Memo"}, "gated": "SERVER_DEFAULT", "derived": "from:SERVER_DEFAULT"}),
            Some("Row 2: uploaded values for restricted columns were not adopted: gated"),
            Some("profile.note"),
        ),
        (
            "open",
            "title,profile.note,gated,reason\nopen,Memo,Changed,Needed\n",
            json!({"title": "open", "gated": "Changed", "reason": "Needed", "derived": "from:Changed"}),
            Some("Row 2: uploaded values for restricted columns were not adopted: profile.note"),
            Some("not adopted: gated"),
        ),
    ] {
        let html = crate::fly::strip_kx_anchors(
            &import::run(&dependent, &page, Some("a.csv"), csv.as_bytes())
                .await
                .unwrap_or_else(|e| panic!("{name}: {} {}", e.status, e.document)),
        );
        let created = std::mem::take(&mut *dependent.created.lock().unwrap());
        assert_eq!(created, vec![expected_row], "{name}: {html}");
        if let Some(expected) = expected_receipt {
            assert!(html.contains(expected), "{name}: {html}");
        }
        if let Some(forbidden) = forbidden_receipt {
            assert!(!html.contains(forbidden), "{name}: {html}");
        }
    }

    let oscillating = CustomSchemaRows {
        schema: Schema::new()
            .component(TextInput::make("title").required())
            .component(
                TextInput::make("self_lock")
                    .readonly_if(|c: &ClosureCtx<'_>| {
                        c.get("self_lock").and_then(Value::as_str) == Some("BAD")
                    })
                    .saved(true),
            ),
        blank: json!({"self_lock": "SAFE"}),
        created: Default::default(),
    };
    let html = crate::fly::strip_kx_anchors(
        &import::run(
            &oscillating,
            &page,
            Some("a.csv"),
            b"title,self_lock\nA,BAD\n",
        )
        .await
        .unwrap_or_else(|e| panic!("oscillating: {} {}", e.status, e.document)),
    );
    assert_eq!(
        *oscillating.created.lock().unwrap(),
        vec![json!({"title": "A", "self_lock": "SAFE"})]
    );
    assert!(
        html.contains("Row 2: uploaded values for restricted columns were not adopted: self_lock"),
        "{html}"
    );
}
