//! 导入失败行按字段标签说明原因，每个字段只给第一条不通过的规则：整数错误不与范围错误并列。

use crate::fly::resource::transfer::{PanelGate, ResourceTransfer, TransferRequest, TransferRoute};
use crate::fly::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::{Language, Rule, Schema, TextInput, Viewer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<Value>>>);

impl ResourceContract for Lines {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Line".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("item").label("Item").rule(Rule::required()))
            .component(
                TextInput::make("quantity")
                    .label("Quantity")
                    .rule(Rule::required())
                    .rule(Rule::integer())
                    .rule(Rule::between(1.0, 100.0)),
            )
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Line not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut rows = self.0.lock().unwrap();
        rows.push(data.clone());
        Ok(rows.len() as u64)
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }
}

#[tokio::test]
async fn a_failed_import_row_names_the_field_label_and_its_first_failed_rule() {
    let lines = Lines::default();
    let gate: PanelGate = Arc::new(|_, _, _| Box::pin(async { Ok(true) }));
    let source = lines.clone();
    let handler = ResourceTransfer::new(
        Arc::new(move || source.clone()),
        ResourceRoutes::new("/lines"),
        gate,
    );
    let transfer = TransferRoute::new("/lines".to_owned(), false, true, Arc::new(handler));
    let request = TransferRequest {
        viewer: Viewer::anonymous(),
        params: BTreeMap::new(),
        query: None,
        language: Language::default(),
        csrf: String::new(),
    };
    let csv = "item,quantity\n,3\nPen,abc\nInk,5\n";
    let page = transfer.import(request, csv.as_bytes().to_vec()).await;
    let page = page.unwrap_or_else(|failure| panic!("{}", failure.document));
    assert_eq!(lines.0.lock().unwrap().len(), 1);
    let row = |line: &str| {
        let start = page
            .find(&format!("Row {line}: "))
            .unwrap_or_else(|| panic!("row {line}: {page}"));
        let end = start + page[start..].find("</li>").expect("row end");
        page[start..end].to_owned()
    };
    assert!(row("2").starts_with("Row 2: Item: "), "{page}");
    let quantity = row("3");
    assert!(quantity.starts_with("Row 3: Quantity: "), "{quantity}");
    assert!(quantity.contains("must be an integer"), "{quantity}");
    assert!(
        !quantity.contains("between"),
        "整数错误不与范围错误并列：{quantity}"
    );
    assert_eq!(
        quantity.matches("must be").count(),
        1,
        "同一字段只给一条：{quantity}"
    );
}
