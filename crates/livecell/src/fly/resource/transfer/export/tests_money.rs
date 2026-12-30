use super::*;
use crate::fly::resource::ResourceAccess;
use crate::sdui::table::RecordSource;
use crate::sdui::{MoneyColumn, MultiMoneyColumn, Schema, Table, TextColumn};
use kxed_utils::money::Currency;
use serde_json::json;

struct Ledger;

impl ResourceContract for Ledger {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Ledger".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/ledger")
    }

    fn table(state: &TableState) -> Table {
        Currency::from_static("EXPSIX").register_decimals(6);
        Table::make(state)
            .column(TextColumn::make("id"))
            .column(
                MoneyColumn::make("amount")
                    .currency_field("meta.currency")
                    .signed()
                    .zero_placeholder("-"),
            )
            .column(
                MoneyColumn::make("fine")
                    .currency(Currency::from_static("USD"))
                    .scale(6),
            )
            .column(MultiMoneyColumn::make("wallet"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![
            json!({"id": 1, "amount": 123456789, "meta": {"currency": "USD"}, "fine": 1,
                   "wallet": {"USD": 500, "INR": 12000, "JPY": 1500, "EXPSIX": 1_234_567}}),
            json!({"id": 2, "amount": -5, "meta": {"currency": "JPY"}, "fine": -1_500_000,
                   "wallet": {"INR": -12000, "USD": 0}}),
            json!({"id": 3, "amount": 0, "meta": {"currency": "EXPSIX"}, "fine": null,
                   "wallet": {}}),
            json!({"id": 4, "amount": null, "wallet": null}),
            json!({"id": 5, "amount": "=1+1", "fine": "@x",
                   "wallet": {"=cmd": -100, "USD": 200}}),
            json!({"id": 6, "wallet": "=1+1"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
}

#[tokio::test]
async fn exported_money_is_in_major_units_and_stays_formula_safe() {
    let request = TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(Ledger),
        Ledger::routes(),
        &request,
        &TransferFormats::csv_only(),
    )
    .await
    .unwrap();
    let bytes: Vec<u8> = download
        .body
        .flat_map(|chunk| stream::iter(chunk.unwrap()))
        .collect()
        .await;
    let csv = String::from_utf8(bytes).unwrap();
    let rows: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(
        rows,
        [
            "1,1234567.89,0.000001,EXPSIX 1.234567 / INR 120.00 / JPY 1500 / USD 5.00",
            "2,-5,-1.500000,INR -120.00 / USD 0.00",
            "3,0.000000,,",
            "4,,,",
            // 解析不了的取值按原值写出；非法币种代码不落进文件，拼出的公式前缀照样转义。
            "5,'=1+1,'@x,'-1.00 / USD 2.00",
            "6,,,'=1+1",
        ]
    );
}
