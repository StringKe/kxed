use super::*;
use crate::fly::resource::ResourceAccess;
use crate::sdui::table::RecordSource;
use crate::sdui::{BadgeColumn, BooleanColumn, Schema, Table, TextColumn};
use serde_json::json;

struct Accounts;

impl ResourceContract for Accounts {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Account".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/accounts")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("id").label("ID"))
            .column(
                BadgeColumn::make("status")
                    .label("状态")
                    .labels([("active", "正常"), ("disabled", "=已停用")]),
            )
            .column(
                BooleanColumn::make("verified")
                    .label("已验证")
                    .true_label("已验")
                    .false_label("未验"),
            )
            .column(
                BadgeColumn::make("source")
                    .label("来源")
                    .labels([("web", "网页")])
                    .format_state_using("按行计算"),
            )
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![
            json!({"id": 1, "status": "active", "verified": true, "source": "web"}),
            json!({"id": 2, "status": "disabled", "verified": 0, "source": "web"}),
            json!({"id": 3, "status": "frozen", "verified": null, "source": null}),
            json!({"id": 4, "status": "active", "verified": "1", "source": "web"}),
            json!({"id": 5, "status": "active", "verified": "0", "source": "web"}),
            json!({"id": 6, "status": "active", "verified": " TRUE ", "source": "web"}),
            json!({"id": 7, "status": "active", "verified": "yes", "source": "web"}),
            json!({"id": 8, "status": "active", "verified": "off", "source": "web"}),
            json!({"id": 9, "status": "active", "verified": 1.0, "source": "web"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
}

#[tokio::test]
async fn exported_states_use_the_list_labels_and_keep_unregistered_values() {
    let request = TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: Default::default(),
        query: None,
        language: Default::default(),
        csrf: String::new(),
    };
    let download = run(
        Arc::new(Accounts),
        Accounts::routes(),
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
            "1,正常,已验,web",
            "2,'=已停用,未验,web",
            "3,frozen,,",
            "4,正常,已验,web",
            "5,正常,未验,web",
            "6,正常,已验,web",
            "7,正常,已验,web",
            "8,正常,未验,web",
            "9,正常,已验,web",
        ]
    );
}
